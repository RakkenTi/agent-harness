//! Inspect real time-ordered frames in the standalone export. A decoder
//! receives one read-only copy and a fresh output directory. It cannot run
//! generator code or use the project's environment.
use super::*;
use std::io::Read;
mod cue;

const MAX_FRAMES: usize = 5400;
const FRAME_BYTES: usize = 128 * 128 * 4;

fn format(name: &str) -> Result<&'static str> {
    Ok(
        match name
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "gif" => "gif",
            "apng" => "apng",
            "mp4" | "mov" | "m4v" => "mov",
            "avi" => "avi",
            "webm" | "mkv" => "matroska",
            "mpeg" | "mpg" => "mpeg",
            "ogv" => "ogg",
            "wmv" => "asf",
            "flv" => "flv",
            _ => bail!(
                "Export {name} as an animated GIF, APNG or standalone video, or verify it in an active scene."
            ),
        },
    )
}

fn exports(c: &Candidate) -> impl Iterator<Item = &String> {
    c.touched.iter().filter(|p| asset(p) == Some(Asset::Motion))
}

fn sources(c: &Candidate) -> Result<String> {
    ensure!(
        exports(c).next().is_some(),
        "No changed playable animation export. Include it or supply an active scene."
    );
    let mut entries = Vec::new();
    for name in &c.touched {
        if asset(name) == Some(Asset::Motion) || c.path.join(name).is_file() {
            let original = projects::within(&c.path, name, true)?;
            entries.push((name.as_str(), artifacts::digest(&original)?));
        }
    }
    entries.sort();
    for program in ["ffmpeg", "ffprobe"] {
        entries.push((
            program,
            artifacts::digest(
                &process::find(program).context("Install standalone FFmpeg and FFprobe.")?,
            )?,
        ));
    }
    Ok(hash(serde_json::to_vec(&entries)?))
}

struct Timeline {
    times: Vec<f64>,
    duration: f64,
    width: i64,
    height: i64,
}

fn seconds(v: &Value) -> Option<f64> {
    v.as_str()?.parse::<f64>().ok().filter(|t| t.is_finite())
}

fn timeline(report: &Value) -> Result<Timeline> {
    let frames = report["frames"]
        .as_array()
        .context("No decodable frames.")?;
    let stream = &report["streams"][0];
    let (width, height) = (n(stream, "width"), n(stream, "height"));
    ensure!(
        report["streams"].as_array().is_some_and(|a| a.len() == 1)
            && stream["codec_type"] == "video"
            && width > 0
            && height > 0
            && width.saturating_mul(height) <= 33_554_432,
        "Supply a single video stream up to 32 megapixels."
    );
    ensure!(
        (2..=MAX_FRAMES).contains(&frames.len()),
        "Use a playable export with 2 to {MAX_FRAMES} frames."
    );
    if let Some(count) = stream["nb_frames"]
        .as_str()
        .and_then(|v| v.parse::<usize>().ok())
    {
        ensure!(
            count == frames.len(),
            "The animation contains an incomplete sequence."
        );
    }
    let times = frames
        .iter()
        .map(|f| seconds(&f["best_effort_timestamp_time"]).context("Missing presentation time."))
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        times.windows(2).all(|pair| pair[1] > pair[0]),
        "Presentation times must be increasing."
    );
    let last = frames.len() - 1;
    let step = seconds(&frames[last]["duration_time"])
        .or_else(|| seconds(&frames[last]["pkt_duration_time"]))
        .filter(|d| *d > 0.0)
        .unwrap_or(times[last] - times[last - 1]);
    let duration = times[last] - times[0] + step;
    ensure!(
        duration > 0.0 && duration <= 90.001,
        "Use an animation of up to 90 seconds with measurable duration."
    );
    Ok(Timeline {
        times,
        duration,
        width,
        height,
    })
}

// Compare visible color and opacity on a fixed sampling grid. Ignore invisible
// RGB noise, minor compression differences and isolated changing bytes.
fn changes(previous: &[u8], next: &[u8]) -> usize {
    previous
        .chunks_exact(4)
        .zip(next.chunks_exact(4))
        .filter(|(a, b)| {
            let visible = |p: &[u8], i: usize| u16::from(p[i]) * u16::from(p[3]) / 255;
            a[3].abs_diff(b[3]) >= 12 || (0..3).any(|i| visible(a, i).abs_diff(visible(b, i)) >= 12)
        })
        .count()
}

fn compare(file: &Path, frames: usize) -> Result<(usize, usize, BTreeSet<usize>, Option<usize>)> {
    let mut raw = fs::File::open(file)?;
    ensure!(
        raw.metadata()?.len() == (frames * FRAME_BYTES) as u64,
        "Frame count disagrees with the independent decoder."
    );
    let mut previous = vec![0; FRAME_BYTES];
    let mut next = vec![0; FRAME_BYTES];
    raw.read_exact(&mut previous)?;
    let first = previous.clone();
    let mut transitions = 0;
    let mut onset = None;
    let mut peak = 0;
    let mut pair = (0, 0);
    for index in 1..frames {
        raw.read_exact(&mut next)?;
        let adjacent = changes(&previous, &next);
        let drift = changes(&first, &next);
        if adjacent >= 4 {
            transitions += 1;
        }
        // Use a stricter floor for timing than for merely detecting a change.
        if adjacent >= 32 {
            onset.get_or_insert(index);
        }
        if adjacent.max(drift) > peak {
            peak = adjacent.max(drift);
            pair = (if drift > adjacent { 0 } else { index - 1 }, index);
        }
        std::mem::swap(&mut previous, &mut next);
    }
    ensure!(
        peak >= 4,
        "Animation is frozen or has no measurable visible change."
    );
    let last = frames - 1;
    let picks = BTreeSet::from([0, last / 3, 2 * last / 3, last, pair.0, pair.1]);
    Ok((transitions, peak, picks, onset))
}

type Previews = Vec<(usize, Vec<u8>)>;

fn decode(
    c: &Candidate,
    name: &str,
    guard: &dyn Fn() -> Result<()>,
    reference: Option<&str>,
) -> Result<(Value, Previews)> {
    let demuxer = format(name)?;
    let boundary = process::Isolation::new()?;
    let private = tempfile::tempdir()?;
    let scratch = tempfile::tempdir()?;
    boundary.initialize(&private, false)?;
    boundary.initialize(&scratch, true)?;
    let home = scratch.path().join("home");
    boundary.home(&home)?;
    let source = projects::within(&c.path, name, true)?;
    ensure!(
        source.metadata()?.len() <= 512 * 1024 * 1024,
        "Use an animation up to 512 MB."
    );
    let stage = |from: &Path, file: &str| -> Result<_> {
        let to = private.path().join(file);
        fs::copy(from, &to)?;
        ensure!(
            artifacts::digest(from)? == artifacts::digest(&to)?,
            "Input changed during animation inspection."
        );
        Ok(to)
    };
    stage(&source, "input")?;
    let probe = stage(
        &process::find("ffprobe").context("Install FFprobe.")?,
        "ffprobe.exe",
    )?;
    let decoder = stage(
        &process::find("ffmpeg").context("Install FFmpeg.")?,
        "ffmpeg.exe",
    )?;
    let input_command = |program: &Path, demuxer: &str| {
        let mut cmd = boundary.command(program, &home);
        cmd.current_dir(process::display(private.path()));
        cmd.args([
            "-v",
            "error",
            "-threads",
            "2",
            "-protocol_whitelist",
            "file",
            "-f",
            demuxer,
        ]);
        if demuxer == "mov" {
            cmd.args(["-enable_drefs", "0", "-use_absolute_path", "0"]);
        }
        cmd
    };
    let command = |program: &Path| input_command(program, demuxer);
    let execute = |cmd: &mut std::process::Command| -> Result<String> {
        let (status, out, err) = process::completed_isolated(cmd, 120, guard, &boundary)?;
        ensure!(
            status.success() && err.trim().is_empty(),
            "Cannot decode the complete animation {name} ({status}). Check the format and standalone FFmpeg installation."
        );
        Ok(out)
    };
    let mut inspect = command(&probe);
    inspect.args(["-select_streams","v","-read_intervals",&format!("%+#{}",MAX_FRAMES+1),"-show_entries",
        "stream=codec_type,codec_name,avg_frame_rate,width,height,nb_frames:frame=best_effort_timestamp_time,duration_time,pkt_duration_time","-of","json","-i","input"]);
    let streams: Value = serde_json::from_str(&execute(command(&probe).args([
        "-show_entries",
        "stream=codec_type",
        "-of",
        "json",
        "-i",
        "input",
    ]))?)?;
    let audio = streams["streams"]
        .as_array()
        .context("Missing stream inventory.")?
        .iter()
        .filter(|s| s["codec_type"] == "audio")
        .count();
    let raw_info: Value = serde_json::from_str(&execute(&mut inspect)?)?;
    let stream = &raw_info["streams"][0];
    let info = timeline(&raw_info)?;
    let count = info.times.len();
    let render = |filter: &str, limit: usize, flags: &[&str], file: &str| -> Result<()> {
        let mut cmd = command(&decoder);
        cmd.args([
            "-nostdin",
            "-n",
            "-xerror",
            "-filter_threads",
            "1",
            "-i",
            "input",
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-vf",
            filter,
            "-fps_mode",
            "passthrough",
            "-frames:v",
            &limit.to_string(),
            "-threads",
            "1",
        ])
        .args(flags)
        .arg(process::display(&scratch.path().join(file)));
        execute(&mut cmd)?;
        Ok(())
    };
    render(
        "scale=128:128:flags=area,format=rgba",
        count + 1,
        &["-f", "rawvideo"],
        "frames.rgba",
    )?;
    let raw = scratch.path().join("frames.rgba");
    let (transitions, peak, mut picks, onset) = compare(&raw, count)?;
    let mut timing = None;
    if let Some(sound) = reference {
        ensure!(
            audio == 1,
            "Export the animation with the delivered sound mixed into one audio track. Separate files alone cannot establish timing."
        );
        let first =
            onset.context("No clear first movement. Use an active scene for event timing.")?;
        ensure!(
            info.times[0].abs() <= 90.0,
            "Unexpected video start timestamp."
        );
        let path = projects::within(&c.path, sound, true)?;
        ensure!(
            path.metadata()?.len() <= 24 * 1024 * 1024,
            "Provide a short sound effect up to 24 MiB."
        );
        stage(&path, "cue")?;
        let pcm = |file: &str, format: &str, max_samples: usize| -> Result<Vec<i16>> {
            let out = scratch.path().join(format!("{file}.pcm"));
            let mut cmd = input_command(&decoder, format);
            cmd.args(["-nostdin", "-n", "-xerror", "-filter_threads", "1"]);
            // Keep the container clock, including an audio stream that starts
            // after the first video frame. Resetting each stream loses offsets.
            if file == "input" {
                cmd.arg("-copyts");
            }
            cmd.args([
                "-i", file, "-map", "0:a:0", "-vn", "-sn", "-ac", "1", "-ar", "16000",
            ]);
            if file == "input" {
                cmd.args([
                    "-af",
                    &format!(
                        "asetpts=PTS-({:.8})/TB,aresample=16000:async=1:first_pts=0",
                        info.times[0]
                    ),
                ]);
            }
            cmd.args(["-fs", &(2 * max_samples + 2).to_string(), "-f", "s16le"])
                .arg(process::display(&out));
            execute(&mut cmd)?;
            let len = out.metadata()?.len();
            ensure!(
                len > 0 && len <= (max_samples * 2) as u64 && len % 2 == 0,
                "Supply a cue up to ten seconds long and a video up to 90 seconds."
            );
            Ok(fs::read(out)?
                .chunks_exact(2)
                .map(|x| i16::from_le_bytes([x[0], x[1]]))
                .collect())
        };
        let reference = pcm("cue", super::audio::demuxer(sound)?, 160_000)?;
        let track = pcm("input", demuxer, 1_441_600)?;
        guard()?;
        let sample = cue::match_cue(&track, &reference)?;
        let cue_time = sample as f64 / 16_000.0;
        let movement = info.times[first] - info.times[0];
        let error = cue_time - movement;
        let tolerance = (info.times[first] - info.times[first - 1]).clamp(0.04, 0.10);
        ensure!(
            cue_time < info.duration && error.abs() <= tolerance,
            "The delivered sound starts at {:.0} ms and first visible movement at {:.0} ms. Align the cue within {:.0} ms or use a measured scene event for another sync point.",
            cue_time * 1000.,
            movement * 1000.,
            tolerance * 1000.
        );
        picks.extend([first - 1, first]);
        timing = Some(
            json!({"reference":sound,"cueSample16kHz":sample,"firstMovementFrame":first,
           "movementMs":(movement*1000.).round() as i64,"offsetMs":(error*1000.).round() as i64,
           "toleranceMs":(tolerance*1000.).round() as i64}),
        );
    }
    guard()?;
    let select = picks
        .iter()
        .map(|i| format!("eq(n,{i})"))
        .collect::<Vec<_>>()
        .join("+");
    let filter = format!(
        "select='{select}',scale=w='min(iw,768)':h='min(ih,768)':force_original_aspect_ratio=decrease,format=rgba"
    );
    render(
        &filter,
        picks.len(),
        &["-c:v", "png", "-f", "image2"],
        "view-%02d.png",
    )?;
    let mut previews = Vec::new();
    let mut shown = Vec::new();
    for (i, frame) in picks.into_iter().enumerate() {
        let file = projects::within(scratch.path(), &format!("view-{:02}.png", i + 1), true)?;
        let (w, h) = image::image_dimensions(&file)?;
        ensure!(
            w > 0 && h > 0 && w <= 768 && h <= 768 && file.metadata()?.len() <= 4 * 1024 * 1024,
            "Invalid animation preview."
        );
        previews.push((frame, fs::read(file)?));
        shown.push(
            json!({"frame":frame,"ms":((info.times[frame]-info.times[0])*1000.0).round() as i64}),
        );
    }
    let summary = json!({"file":name,"pixels":[info.width,info.height],"codec":stream["codec_name"],"fps":stream["avg_frame_rate"],"audioStreams":audio,"frames":count,"durationMs":(info.duration*1000.0).round() as i64,
        "visibleTransitions":transitions,"peakChangedPixelsOn128Grid":peak,"previews":shown});
    let mut summary = summary;
    if let Some(timing) = timing {
        summary["firstMovementSync"] = timing;
    }
    Ok((summary, previews))
}

fn sync_digest(source: &str) -> String {
    hash(format!("standalone-first-motion-v1/{source}"))
}

pub(super) fn run(
    h: &Harness,
    project: &str,
    c: &Candidate,
    task: &Value,
    guard: &dyn Fn() -> Result<()>,
    sync: bool,
) -> Result<Observation> {
    let _scope = h.tool_scope(project, Some(task), &["ffprobe", "ffmpeg"])?;
    let reference = if sync {
        let sounds: Vec<_> = c
            .touched
            .iter()
            .filter(|s| asset(s) == Some(Asset::Sound))
            .collect();
        ensure!(
            exports(c).count() == 1 && sounds.len() == 1,
            "For standalone timing, deliver one video with embedded sound and its matching effect. For multiple cues or other events, provide a testable scene."
        );
        Some(sounds[0].as_str())
    } else {
        None
    };
    let start = sources(c)?;
    let mut reports = Vec::new();
    let mut images = Vec::new();
    for name in exports(c) {
        guard()?;
        let (report, previews) = decode(c, name, guard, reference)
            .map_err(|e| anyhow::anyhow!("Checking motion in {name}. {e:#}"))?;
        for (index, bytes) in previews {
            guard()?;
            let file = tempfile::NamedTempFile::new_in(&c.folder)?;
            fs::write(file.path(), bytes)?;
            let item = h.retain_file(
                project,
                "verification",
                &format!("animation-{}-{index}.png", &hash(name)[..12]),
                file.path(),
                false,
                &format!("Frame {index} of {name}"),
            )?;
            images.push(s(&item, "id").to_owned());
        }
        reports.push(report);
    }
    ensure!(
        start == sources(c)?,
        "An input or decoder changed during animation verification."
    );
    Ok(Observation {
        observed: format!(
            "Independent decoded motion and preview order {}",
            json!(reports)
        ),
        artifacts: images.clone(),
        images,
        capture: None,
        fingerprint: if sync { sync_digest(&start) } else { start },
    })
}

pub(super) fn verify(
    h: &Harness,
    project: &str,
    c: &Candidate,
    proof: &Observation,
    sync: bool,
) -> Result<()> {
    let _scope = h.tool_scope(project, None, &["ffprobe", "ffmpeg"])?;
    let source = sources(c)?;
    ensure!(
        proof.capture.is_none()
            && proof.images.len() >= 2
            && (proof.fingerprint == sync_digest(&source)
                || (!sync && proof.fingerprint == source)),
        "The animation or its dependencies changed. Repeat verification."
    );
    Ok(())
}

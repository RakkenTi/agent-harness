use super::*;
use crate::process;

fn waveform(pcm: &[u8], file: &Path) -> Result<()> {
    let samples = pcm
        .chunks_exact(2)
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
        .collect::<Vec<_>>();
    ensure!(!samples.is_empty(), "Empty PCM stream.");
    let mut image = image::RgbImage::from_pixel(960, 224, image::Rgb([24, 29, 39]));
    for x in 0..960 {
        let start = x * samples.len() / 960;
        let end = ((x + 1) * samples.len() / 960).max(start + 1);
        let (lo, hi) = samples[start..end]
            .iter()
            .fold((0i32, 0i32), |(lo, hi), &v| {
                (lo.min(v.into()), hi.max(v.into()))
            });
        image.put_pixel(x as u32, 112, image::Rgb([67, 77, 95]));
        if hi != lo {
            for y in (112 - hi * 108 / 32768)..=(112 - lo * 108 / 32768) {
                image.put_pixel(x as u32, y as u32, image::Rgb([104, 214, 189]));
            }
        }
    }
    image.save(file)?;
    Ok(())
}

pub(super) fn demuxer(name: &str) -> Result<&'static str> {
    Ok(
        match name
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "wav" => "wav",
            "aiff" | "aif" => "aiff",
            "mp3" => "mp3",
            "ogg" | "opus" => "ogg",
            "flac" => "flac",
            "aac" => "aac",
            "m4a" => "mov",
            _ => bail!("No safe sound decoder for {name}. Export a standalone WAV file."),
        },
    )
}

fn source_digest(c: &Candidate) -> Result<String> {
    let mut inputs = Vec::new();
    for name in c
        .touched
        .iter()
        .filter(|name| asset(name) == Some(Asset::Sound))
    {
        let path = projects::within(&c.path, name, true)?;
        inputs.push((name.as_str(), artifacts::digest(&path)?));
    }
    ensure!(
        !inputs.is_empty(),
        "No standalone audio file was delivered. Attach the sound to a testable scene or include a WAV, OGG or FLAC."
    );
    for binary in ["ffmpeg", "ffprobe"] {
        inputs.push((
            binary,
            artifacts::digest(&process::find(binary).context("Audio tools unavailable.")?)?,
        ));
    }
    Ok(hash(serde_json::to_vec(&inputs)?))
}

pub(super) fn run(
    h: &Harness,
    project: &str,
    c: &Candidate,
    task: &Value,
    guard: &dyn Fn() -> Result<()>,
) -> Result<Observation> {
    let _scope = h.tool_scope(project, Some(task), &["ffprobe", "ffmpeg"])?;
    let start = source_digest(c)?;
    let mut details = Vec::new();
    let mut files = Vec::new();
    let mut images = Vec::new();
    for name in c
        .touched
        .iter()
        .filter(|name| asset(name) == Some(Asset::Sound))
    {
        guard()?;
        let path = projects::within(&c.path, name, true)?;
        let temp = tempfile::Builder::new()
            .prefix("decode-")
            .tempdir_in(&c.folder)?;
        let raw = temp.path().join("samples.pcm");
        let wav = temp.path().join("sound.wav");
        let graph = temp.path().join("wave.png");
        let input = [
            "-protocol_whitelist",
            "file,pipe",
            "-f",
            demuxer(name)?,
            "-i",
        ];
        let mut probe = process::hidden(process::find("ffprobe").context("Install FFprobe.")?);
        probe.args(["-v","error","-show_entries","stream=codec_name,codec_type,sample_fmt,channels,sample_rate,bits_per_sample,duration:format=duration","-of","json"]).args(input).arg(process::display(&path));
        let (status, out, _) = process::completed_while(&mut probe, &[], 30, guard)?;
        ensure!(
            status.success(),
            "Cannot inspect {name} as a standalone audio file."
        );
        let meta: Value = serde_json::from_str(&out)?;
        let stream = &meta["streams"][0];
        ensure!(
            meta["streams"].as_array().is_some_and(|s| s.len() == 1)
                && stream["codec_type"] == "audio",
            "Use a file containing exactly one audio stream."
        );
        let mut decode = process::hidden(process::find("ffmpeg").context("Install FFmpeg.")?);
        decode
            .args(["-nostdin", "-n", "-v", "error", "-xerror", "-threads", "2"])
            .args(input)
            .arg(process::display(&path))
            .args([
                "-vn", "-t", "90.1", "-ac", "1", "-ar", "24000", "-f", "s16le",
            ])
            .arg(process::display(&raw))
            .args(["-vn", "-t", "90.1", "-c:a", "pcm_s16le"])
            .arg(process::display(&wav));
        let (status, _, _) = process::completed_while(&mut decode, &[], 150, guard)?;
        ensure!(
            status.success(),
            "Cannot decode {name}. Repair the deliverable and retry."
        );
        let metrics = crate::game::samples(&raw)?;
        if n(&metrics, "peak") <= 128
            || n(&metrics, "clipped") * 1000 >= n(&metrics, "count")
            || !metrics["onsetMs"].is_number()
        {
            return Err(defect(&format!(
                "{name} contains silence or frequent clipping. Inspect its waveform."
            )));
        }
        waveform(&fs::read(&raw)?, &graph)?;
        guard()?;
        let prefix = format!("sound-{}", &hash(name)[..12]);
        let audio = h.retain_file(
            project,
            "verification",
            &format!("{prefix}.wav"),
            &wav,
            false,
            &format!("Decoded sound from {name}"),
        )?;
        let wave = h.retain_file(
            project,
            "verification",
            &format!("{prefix}.png"),
            &graph,
            false,
            &format!("Waveform of {name}"),
        )?;
        files.push(s(&audio, "id").to_owned());
        files.push(s(&wave, "id").to_owned());
        images.push(s(&wave, "id").to_owned());
        details.push(json!({"file":name,"stream":stream,"monoMeasurement":metrics}));
    }
    ensure!(start == source_digest(c)?, "Audio changed while decoding.");
    Ok(Observation {
        observed: format!(
            "Direct FFprobe and PCM measurements in waveform order {}",
            json!(details)
        ),
        artifacts: files,
        images,
        capture: None,
        fingerprint: start,
    })
}

pub(super) fn verify(h: &Harness, project: &str, c: &Candidate, proof: &Observation) -> Result<()> {
    let _scope = h.tool_scope(project, None, &["ffprobe", "ffmpeg"])?;
    ensure!(
        proof.capture.is_none() && proof.fingerprint == source_digest(c)?,
        "The audio source or decoder has changed. Repeat verification."
    );
    Ok(())
}

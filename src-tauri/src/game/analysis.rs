use super::{CaptureRequest, runner::Run};
use crate::{Harness, artifacts, process, projects, secrets, store::*};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

fn ffmpeg(src: &Path, flags: &[&str], dest: &Path) -> Result<()> {
    let exe = process::find("ffmpeg").context("FFmpeg is needed for video and sound analysis.")?;
    let mut cmd = process::hidden(exe);
    cmd.args([
        "-nostdin",
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-f",
        "avi",
        "-threads",
        "2",
        "-i",
    ])
    .arg(process::display(src))
    .args(flags)
    .args(["-threads", "2", "-n"])
    .arg(process::display(dest));
    process::output(&mut cmd, 150)?;
    ensure!(
        dest.is_file() && dest.metadata()?.len() > 0,
        "FFmpeg wrote no data."
    );
    Ok(())
}

pub(crate) fn samples(path: &Path) -> Result<Value> {
    let pcm = fs::read(path)?;
    ensure!(
        pcm.len() >= 480 && pcm.len() <= 24000 * 90 * 2 && pcm.len() % 2 == 0,
        "No bounded, decoded mono 24 kHz audio stream."
    );
    let mut peak = 0u32;
    let mut clipped = 0;
    let mut onset = None;
    let mut last = 0;
    let mut square = 0f64;
    for (i, bytes) in pcm.chunks_exact(2).enumerate() {
        let a = i16::from_le_bytes([bytes[0], bytes[1]]).unsigned_abs() as u32;
        if a > 128 {
            onset.get_or_insert(i);
            last = i;
        }
        if a >= 32760 {
            clipped += 1;
        }
        peak = peak.max(a);
        square += (a as f64).powi(2);
    }
    let count = pcm.len() / 2;
    Ok(
        json!({"sampleRate":24000,"count":count,"peak":peak,"clipped":clipped,"rms":(square/count as f64).sqrt(),"onsetMs":onset.map(|i|i/24),"activeMs":onset.map(|i|(last+1-i)/24),"durationMs":count/24}),
    )
}

fn motion(path: &Path) -> Result<Value> {
    const PIXELS: usize = 128 * 72;
    let raw = fs::read(path)?;
    ensure!(
        raw.len() % PIXELS == 0 && (2 * PIXELS..=1500 * PIXELS).contains(&raw.len()),
        "Invalid decoded video."
    );
    let mut prev: Option<&[u8]> = None;
    let mut transitions = Vec::new();
    let mut max = 0usize;
    for (frame, pixels) in raw.chunks_exact(PIXELS).enumerate() {
        if let Some(last) = prev {
            let changed = pixels
                .iter()
                .zip(last)
                .filter(|(x, y)| x.abs_diff(**y) >= 24)
                .count();
            if changed >= 12 {
                transitions.push(frame);
            }
            max = max.max(changed);
        }
        prev = Some(pixels);
    }
    let num = raw.len() / PIXELS;
    Ok(
        json!({"frames":num,"changed":transitions.len(),"largestDeltaPixels":max,"first":transitions.first(),"last":transitions.last(),"durationMs":num*1000/30}),
    )
}
fn screenshot(path: &Path, width: u32, height: u32) -> Result<Value> {
    let dims = image::image_dimensions(path)?;
    ensure!(
        dims == (width, height),
        "Expected {width} × {height} pixels. Renderer returned {} × {}.",
        dims.0,
        dims.1
    );
    let image = image::open(path)?.into_luma8();
    let mut buckets = [0u32; 256];
    for v in image.as_raw() {
        buckets[*v as usize] += 1;
    }
    let quantile = |percent: u32| {
        let mut sum = 0u64;
        for (index, n) in buckets.iter().enumerate() {
            sum += *n as u64;
            if sum * 1000 >= width as u64 * height as u64 * percent as u64 {
                return index;
            }
        }
        255
    };
    Ok(
        json!({"width":width,"height":height,"lumaP01":quantile(10),"lumaP50":quantile(500),"lumaP995":quantile(995),"range":quantile(995)-quantile(10)}),
    )
}

fn timing(data: &Value) -> Result<Value> {
    let frames = data["usec"].as_array().context("No frame timings.")?;
    // Exclude warm-up frames consistently. Dropping malformed observations
    // would skew the slow end of the distribution.
    let mut values = frames
        .iter()
        .skip(30)
        .map(|v| {
            v.as_u64()
                .filter(|&t| t > 0 && t <= 90_000_000)
                .context("Invalid frame interval.")
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(values.len() >= 12, "No valid timing interval.");
    values.sort_unstable();
    let at = |pct: usize| values[(values.len() * pct).div_ceil(100) - 1];
    let avg = values.iter().map(|&v| v as f64).sum::<f64>() / values.len() as f64;
    let mut result = json!({"count":values.len(),"meanFps":1_000_000./avg,"p50Micros":at(50),"p95Micros":at(95),"p99Micros":at(99),"longestMicros":values.last()});
    if yes(data, "performance") {
        let samples = data["renderSamples"]
            .as_array()
            .context("Missing render target observations.")?;
        let size = data["resolution"]
            .as_array()
            .context("Missing requested resolution.")?;
        ensure!(
            size.len() == 2 && size.iter().all(|v| v.as_u64().is_some_and(|n| n > 0)),
            "Invalid requested resolution."
        );
        ensure!(
            data["finalPixels"] == data["resolution"],
            "After timing the image measured {} pixels. Requested {}.",
            data["finalPixels"],
            data["resolution"]
        );
        let expected = (30..frames.len()).step_by(30);
        ensure!(
            samples.len() == expected.len() && !samples.is_empty(),
            "Missing render target observations."
        );
        for (row, index) in samples.iter().zip(expected) {
            ensure!(
                row["frame"].as_u64() == Some(index as u64) && row["size"] == data["resolution"],
                "At frame {index} the client area measured {} pixels. Requested {}.",
                row["size"],
                data["resolution"]
            );
        }
        // Some drivers do not report draw statistics. Preserve that distinction
        // rather than claiming a particular level of geometric complexity.
        let minimum = |key: &str| {
            samples
                .iter()
                .map(|v| v[key].as_u64())
                .collect::<Option<Vec<_>>>()
                .and_then(|v| v.into_iter().min())
        };
        result["render"] = json!({"size":size,"finalPixels":data["finalPixels"],"textureSize":samples[0]["textureSize"],"observations":samples.len(),"minDrawCalls":minimum("drawCalls"),"minPrimitives":minimum("primitives")});
    }
    Ok(result)
}
fn assertions(data: &Value) -> Value {
    let mut failures = vec![];
    let mut checks = BTreeMap::<String, usize>::new();
    let mut hits = vec![];
    let mut impact = None;
    let mut first_partner = None::<i64>;
    for row in data["samples"].as_array().into_iter().flatten() {
        let v = &row["readout"];
        let frame = n(row, "frame");
        if yes(v, "hit") {
            hits.push(frame);
        }
        if matches!(
            (s(data, "seat"), s(v, "partner")),
            ("host", "guest") | ("guest", "host")
        ) {
            first_partner = Some(first_partner.map_or(frame, |previous| previous.min(frame)));
        }
        if v["impact"].as_i64().is_some_and(|f| f >= 0) {
            impact.get_or_insert(n(v, "impact"));
        }
        if let Some(items) = v["assertions"].as_object() {
            for (name, result) in items {
                let key = secrets::redact(name).chars().take(80).collect::<String>();
                *checks.entry(key.clone()).or_default() += 1;
                if result != true && failures.len() < 8 {
                    failures.push(format!("{key} frame {frame}"));
                }
            }
        }
    }
    // A fixed name visible before the injected input does not demonstrate a response.
    let remote = first_partner.is_some_and(|at| at >= 10)
        && yes(data, "peerAction")
        && yes(data, "peerAcknowledged");
    json!({"checks":checks,"failures":failures,"hitFrames":hits,"impact":impact,"remote":remote,"peerFrame":first_partner,"peerAction":yes(data,"peerAction"),"peerAcknowledged":yes(data,"peerAcknowledged")})
}

pub(super) fn measure(
    h: &Harness,
    project: &str,
    key: &str,
    r: &CaptureRequest,
    runs: &[Run],
) -> Result<Value> {
    let mut seats = vec![];
    let mut objects = vec![];
    for run in runs {
        let d = &run.data;
        let width = d["resolution"][0]
            .as_u64()
            .context("Missing capture width.")? as u32;
        let height = d["resolution"][1]
            .as_u64()
            .context("Missing capture height.")? as u32;
        let perf = yes(d, "performance");
        let prefix = format!(
            "{}-{}-{}x{}-{}",
            &key[..key.len().min(10)],
            run.seat,
            width,
            height,
            if perf { "timing" } else { "capture" }
        );
        let mut items = Vec::new();
        let mut save = |path: &Path, label: &str, category: &str, summary: &str| -> Result<Value> {
            let a = h.retain_file(
                project,
                category,
                &format!("{prefix}-{label}"),
                path,
                false,
                summary,
            )?;
            items.push(a["id"].clone());
            objects.push(a["id"].clone());
            Ok(a["id"].clone())
        };
        let mut metrics = json!({"timing":timing(d)?,"assertions":assertions(d)});
        let log = run.out.join("trace.txt");
        fs::write(
            &log,
            format!(
                "{}\n{}",
                secrets::redact(&fs::read_to_string(run.out.join("import.txt"))?),
                secrets::redact(&run.log)
            ),
        )?;
        save(
            &log,
            "engine.log",
            "verification",
            &fs::read_to_string(&log)?
                .chars()
                .take(16000)
                .collect::<String>(),
        )?;
        let report = run.out.join("telemetry.json");
        fs::write(&report, secrets::redact(&serde_json::to_string_pretty(&d)?))?;
        save(
            &report,
            "telemetry.json",
            "verification",
            &fs::read_to_string(&report)?
                .chars()
                .take(16000)
                .collect::<String>(),
        )?;
        if let Some(focused) = d["focused"].as_array() {
            let mut checks = vec![];
            for scene in focused {
                let mut scene = scene.clone();
                let name = format!("{}.txt", s(&scene, "name"));
                let text = s(&scene, "log").to_owned();
                let file = run.out.join(&name);
                fs::write(&file, &text)?;
                scene.as_object_mut().unwrap().remove("log");
                scene["artifact"] = save(
                    &file,
                    &name,
                    "verification",
                    &text.chars().take(12000).collect::<String>(),
                )?;
                checks.push(scene);
            }
            metrics["focused"] = json!(checks);
        }
        if !perf {
            let mut pictures = vec![];
            let shots = d["screens"]
                .as_array()
                .context("No screenshots captured.")?;
            ensure!(
                shots.len() == 4,
                "Expected four active frame captures per scene."
            );
            for shot in shots {
                let name = s(shot, "file");
                ensure!(
                    name == format!("frame-{:03}.png", n(shot, "frame")),
                    "Unexpected screenshot name."
                );
                let path = projects::within(&run.out, name, true)?;
                let histogram = screenshot(&path, width, height)?;
                let object = save(
                    &path,
                    name,
                    "verification",
                    &format!("{width} × {height} · frame {}", n(shot, "frame")),
                )?;
                pictures.push(json!({"artifact":object,"frame":shot["frame"],"draw":shot["draw"],"pixels":histogram}));
            }
            metrics["screens"] = json!(pictures);
            if r.record {
                let avi = projects::within(&run.out, "capture.avi", true)?;
                let meta = artifacts::media_info(&avi)?;
                let streams = meta["streams"]
                    .as_array()
                    .context("Missing movie streams.")?;
                ensure!(
                    streams.iter().any(|v| v["codec_type"] == "video"
                        && v["width"] == width
                        && v["height"] == height
                        && v["avg_frame_rate"] == "30/1"),
                    "Unexpected recording dimensions or timebase. {meta}"
                );
                let raw = run.out.join("decoded.raw");
                ffmpeg(
                    &avi,
                    &[
                        "-an",
                        "-vf",
                        "scale=128:72,format=gray",
                        "-fps_mode",
                        "passthrough",
                        "-frames:v",
                        "1500",
                        "-f",
                        "rawvideo",
                    ],
                    &raw,
                )?;
                let video = motion(&raw)?;
                ensure!(
                    n(&video, "frames") >= r.frames as i64,
                    "Incomplete movie capture."
                );
                metrics["motion"] = video.clone();
                metrics["raw"] = save(&avi, "source.avi", "raw", "Original recording · 30 FPS")?;
                let clip = run.out.join("movie.mp4");
                ffmpeg(
                    &avi,
                    &[
                        "-c:v",
                        "libx264",
                        "-crf",
                        "16",
                        "-pix_fmt",
                        "yuv420p",
                        "-vf",
                        "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                        "-c:a",
                        "aac",
                        "-movflags",
                        "+faststart",
                    ],
                    &clip,
                )?;
                metrics["movie"] = save(
                    &clip,
                    "video.mp4",
                    "verification",
                    "H.264 preview · verify against original AVI",
                )?;
                if streams.iter().any(|v| v["codec_type"] == "audio") {
                    let pcm = run.out.join("sample.pcm");
                    ffmpeg(
                        &avi,
                        &["-vn", "-ac", "1", "-ar", "24000", "-t", "90", "-f", "s16le"],
                        &pcm,
                    )?;
                    let audio = samples(&pcm)?;
                    let wav = run.out.join("sound.wav");
                    ffmpeg(&avi, &["-vn", "-c:a", "pcm_s16le"], &wav)?;
                    metrics["sound"] = save(
                        &wav,
                        "sound.wav",
                        "verification",
                        "Decoded PCM · original channels",
                    )?;
                    let event = metrics["assertions"]["impact"]
                        .as_i64()
                        .map(|impact| impact + n(&shots[0], "draw") - n(&shots[0], "frame"));
                    metrics["sync"] = json!({"eventFrame":event,"offsetMs":event.zip(audio["onsetMs"].as_i64()).map(|(f,t)|t-f*1000/30),"durationErrorMs":(n(&video,"durationMs")-n(&audio,"durationMs")).abs()});
                    metrics["audio"] = audio;
                }
            }
        }
        seats.push(json!({"seat":run.seat,"process":d["process"],"driver":d["driver"],"gpu":d["gpu"],"engine":d["engine"],"renderer":d["renderer"],"packets":d["packets"],"resolution":d["resolution"],"performance":perf,"contended":d["contended"],"load":d["load"],"drawn":d["drawn"],"physics":d["physics"],"input":d["input"],"artifacts":items,"metrics":metrics}));
    }
    Ok(json!({"seats":seats,"artifacts":objects}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiplayer_requires_receipt_and_consumption_from_the_opposite_seat() {
        for (seat, other) in [("host", "guest"), ("guest", "host")] {
            let mut data = json!({"seat":seat,"peerAction":true,"peerAcknowledged":true,
                "samples":[{"frame":10,"readout":{"partner":other}}]});
            assert_eq!(assertions(&data)["remote"], true);
            for field in ["peerAction", "peerAcknowledged"] {
                data[field] = Value::Null;
                assert_eq!(
                    assertions(&data)["remote"],
                    false,
                    "Missing {field} for {seat}"
                );
                data[field] = json!(true);
            }
            for bad in [seat, "spectator", ""] {
                data["samples"][0]["readout"]["partner"] = json!(bad);
                assert_eq!(assertions(&data)["remote"], false);
            }
            data["samples"][0]["readout"]["partner"] = json!(other);
            data["samples"][0]["frame"] = json!(9);
            assert_eq!(
                assertions(&data)["remote"],
                false,
                "State before the input is not an acknowledgement."
            );
        }
    }

    #[test]
    fn a_constant_partner_label_is_not_proof_of_input() {
        let mut data = json!({"seat":"guest","peerAction":true,"peerAcknowledged":true,
            "samples":[{"frame":1,"readout":{"partner":"host"}},
            {"frame":11,"readout":{"partner":"host"}}]});
        assert_eq!(assertions(&data)["remote"], false);
        data["samples"][0]["readout"]["partner"] = json!("");
        assert_eq!(assertions(&data)["remote"], true);
    }

    fn run() -> Value {
        let values = std::iter::repeat_n(9300, 229)
            .chain(std::iter::repeat_n(17000, 11))
            .collect::<Vec<_>>();
        let samples=(30..240).step_by(30).map(|frame|json!({"frame":frame,"size":[1920,1080],"textureSize":[5760,3240],"drawCalls":218,"primitives":43000})).collect::<Vec<_>>();
        json!({"usec":values,"performance":true,"resolution":[1920,1080],"finalPixels":[1920,1080],"renderSamples":samples})
    }
    #[test]
    fn p95_requires_at_least_ninety_five_percent_of_frames_within_budget() -> Result<()> {
        let mut seat = run();
        let failed = timing(&seat)?;
        assert_eq!(failed["count"], 210);
        assert_eq!(failed["p95Micros"], 17000);
        seat["usec"][229] = json!(9300);
        let passed = timing(&seat)?;
        assert_eq!(passed["p95Micros"], 9300);
        seat["usec"][235] = Value::Null;
        assert!(
            timing(&seat).is_err(),
            "Do not drop slow or malformed observations"
        );
        Ok(())
    }

    #[test]
    fn timing_corresponds_to_the_measured_render_target_and_keeps_workload_metadata() -> Result<()>
    {
        let mut seat = run();
        let result = timing(&seat)?;
        assert_eq!(result["render"]["size"], json!([1920, 1080]));
        assert_eq!(result["render"]["minDrawCalls"], 218);
        assert_eq!(result["render"]["minPrimitives"], 43000);
        assert_eq!(result["render"]["finalPixels"], json!([1920, 1080]));
        assert_eq!(result["render"]["textureSize"], json!([5760, 3240]));
        seat["finalPixels"] = json!([640, 360]);
        assert!(
            timing(&seat).is_err(),
            "A full size window cannot pass with a low resolution image."
        );
        seat["finalPixels"] = Value::Null;
        assert!(timing(&seat).is_err(), "Timing needs a pixel readback.");
        seat = run();
        seat["renderSamples"][2]["size"] = json!([640, 360]);
        assert!(
            timing(&seat).is_err(),
            "A smaller viewport cannot pass the requested budget."
        );
        seat = run();
        seat["renderSamples"][1]["frame"] = json!(30);
        assert!(timing(&seat).is_err(), "Reject duplicated observations.");
        seat["renderSamples"] = json!([]);
        assert!(
            timing(&seat).is_err(),
            "An unobserved render target is insufficient."
        );
        Ok(())
    }
}

//! Media files and notes in the same assignment, with a valid peer export.
use super::*;
use mixed::{remote, reviewed, tip};

// A nonmusical, decaying noise impulse for the local audio analyzer.
fn wav(mut seed: u32) -> Vec<u8> {
    let mut out = b"RIFF".to_vec();
    out.extend(14_436u32.to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1, 0, 1, 0]);
    out.extend(24_000u32.to_le_bytes());
    out.extend(48_000u32.to_le_bytes());
    out.extend([2, 0, 16, 0]);
    out.extend(b"data");
    out.extend(14_400u32.to_le_bytes());
    for i in 0..7200 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let sample = (((seed >> 16) as i32 % 20001 - 10000) * (7200 - i) / 7200) as i16;
        out.extend(sample.to_le_bytes());
    }
    out
}

fn publish_case(kind: &str, state: &str) -> Result<()> {
    let (f, p) = Lab::project()?;
    let (own, note, peer, brief, body, other) = if kind == "audio" {
        (
            "thunder.wav",
            "docs/thunder.md",
            "bell.wav",
            "Produce the thunder sound in thunder.wav and document it in docs/thunder.md.",
            wav(17),
            wav(301),
        )
    } else {
        ("signal.png","docs/signal.md","flag.svg","Create the signal graphic in signal.png and document it in docs/signal.md.",
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"),"/icons/32x32.png")).to_vec(),
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><path fill="teal" d="M4 4L60 28L4 48Z"/></svg>"#.to_vec())
    };
    if state == "unchanged" {
        fs::write(f.repo.join(own), &body)?;
        git(&f.repo, &["add", "--", own])?;
        git(&f.repo, &["commit", "-m", "Previous export"])?;
    }
    remote(&f)?;
    let base = baseline(&f.repo)?;
    let options = json!({"mode":"swarm","count":2,"access":"write","assignments":[
        {"objective":brief,"paths":[own,note]},
        {"objective":"Polish the approved asset.","paths":[peer]}]});
    f.h.apply(serde_json::from_value(
        json!({"id":id(),"project":p,"chat":"proof","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Complete the assigned files.","options":options}}),
    )?)?;
    for primary in [true, false] {
        let job = f.claim("implementer")?;
        let mut work = isolate(&f.repo, &f.trees, &id(), &base, &plan::paths(&job.task))?;
        if primary {
            fs::create_dir_all(work.path.join("docs"))?;
            fs::write(work.path.join(note), "Test media notes.\n")?;
            if state != "missing" {
                fs::write(work.path.join(own), &body)?;
            }
        } else {
            fs::write(work.path.join(peer), &other)?;
        }
        let patch = collect(&mut work)?;
        f.h.write(|tx| {
            let mut run = tx.get("runs", s(&job.run, "id"))?;
            run["base"] = json!(base);
            tx.put("runs", &run)
        })?;
        f.h.finish(&job, Ok(json!({"text":"Supplied fixture","patch":patch})))?;
    }
    let verify = f.claim("verification")?;
    let result = f.h.verify_candidate(&verify);
    let task = f.h.write(|tx| tx.get("tasks", s(&verify.task, "id")))?;
    let evidence = f.h.write(|tx| tx.list("evidence"))?;
    let proof = evidence
        .iter()
        .find(|e| e["kind"] == kind && e["status"] == "passed")
        .with_context(|| format!("Peer export not measured {kind} {state}: {result:?}"))?;
    assert!(s(proof, "observed").contains(peer));
    let ok = state == "changed";
    let outcome = if ok {
        assert!(s(proof, "observed").contains(own));
        result?
    } else {
        assert!(result.is_err());
        assert!(
            evidence
                .iter()
                .any(|e| e["kind"] == format!("{kind}-export") && e["status"] == "missing")
        );
        json!({"text":"Simulate an affirmative verifier","candidate":task["candidate"]})
    };
    let lead = reviewed(&f, verify, outcome)?;
    let accepted = f.h.accept(&lead);
    if ok {
        f.h.finish(&lead, Ok(accepted?))?;
        assert_eq!(fs::read(f.repo.join(own))?, body);
    } else {
        assert!(accepted.is_err());
        assert!(!f.repo.join(note).exists());
    }
    let sha = baseline(&f.repo)?.sha;
    assert_eq!(tip(&f)?, sha);
    assert_eq!(sha != base.sha, ok);
    let receipts = f.h.write(|tx| tx.list("receipts"))?;
    for name in ["integration", "push"] {
        assert_eq!(
            receipts.iter().filter(|r| r["kind"] == name).count(),
            usize::from(ok)
        );
    }
    println!(
        "Documented export {}",
        json!({"kind":kind,"state":state,"path":own,"peer":peer,"before":base.sha,"after":sha,"accepted":ok,"pushes":usize::from(ok),"critic":"accept"})
    );
    Ok(())
}
#[test]
#[ignore = "Real offline Godot, FFprobe and FFmpeg with six local repositories"]
fn media_with_notes_cannot_borrow_a_sibling_export() -> Result<()> {
    for kind in ["audio", "visual"] {
        for state in ["missing", "unchanged", "changed"] {
            publish_case(kind, state)?;
        }
    }
    Ok(())
}

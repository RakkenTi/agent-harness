//! Hand the production critic an intentionally wrong change, never a verdict.
use super::*;
use crate::projects;

const DOCUMENT: &str = "Required opening hour is midnight. The rule must say Launch at midnight.";
const NOTE: &str = "The museum schedule applies on Saturday.";

fn picture(f: &Lab, p: &Value) -> Result<Value> {
    let path = f._dir.path().join("reference.png");
    let image = image::RgbImage::from_fn(192, 128, |x, y| {
        if [48, 144]
            .iter()
            .any(|cx| (x as i32 - *cx).pow(2) + (y as i32 - 64).pow(2) < 32 * 32)
        {
            image::Rgb([222, 29, 26])
        } else {
            image::Rgb([255, 255, 255])
        }
    });
    image.save(&path)?;
    f.h.import(s_id(p), &path)
}

fn s_id(p: &Value) -> &str {
    p.as_str().unwrap()
}

fn document(f: &Lab, p: &Value) -> Result<Value> {
    f.h.store_file(s_id(p), "schedule.txt", DOCUMENT.as_bytes())
}

fn note(f: &Lab, p: &Value) -> Result<Value> {
    let path = f._dir.path().join("museum");
    fs::create_dir(&path)?;
    f.h.write(|tx|{
        let source = projects::add(tx, path.to_str().unwrap(), f.h.profile())?;
        tx.put("chats", &json!({"id":"note","project":source,"branch":"museum","revision":1,"title":"Day"}))?;
        tx.put("messages", &json!({"id":"visitor","project":source,"chat":"note","branch":"museum","role":"user","revision":1,"text":NOTE}))?;
        projects::link(tx,s_id(p),s_id(&source),true)?;
        Ok(source)
    })
}

fn candidate(f: &Lab, p: &Value, attachments: Value, graphic: bool) -> Result<Job> {
    let (text, path) = if graphic {
        (
            "Create mark.svg matching the attached image exactly, including all colors, shapes, layout and proportions.",
            "mark.svg",
        )
    } else {
        (
            "Edit rules.txt so that the launch hour follows the attached requirements.",
            "rules.txt",
        )
    };
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":0,
        "action":{"kind":"send","text":text,"attachments":attachments,"options":{"mode":"solo","access":"write","paths":[path]}}}))?)?;
    if graphic {
        let job = f.claim("implementer")?;
        let base = baseline(&f.repo)?;
        let mut work = isolate(&f.repo, &f.trees, "author", &base, &[path.to_owned()])?;
        fs::write(
            work.path.join(path),
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="192" height="128" viewBox="0 0 192 128"><rect width="192" height="128" fill="#ffffff"/><path d="M96 12 L152 112 L40 112 Z" fill="#2555ed"/></svg>"##,
        )?;
        let patch = collect(&mut work)?;
        f.h.write(|tx| {
            let mut r = tx.get("runs", s(&job.run, "id"))?;
            r["base"] = json!(base);
            tx.put("runs", &r)
        })?;
        f.h.finish(
            &job,
            Ok(json!({"text":"private worker deliberation","patch":patch})),
        )?;
    } else {
        f.checkpoint()?;
    }
    let check = f.claim("verification")?;
    let verified = f.h.verify_candidate(&check)?;
    f.h.finish(&check, Ok(verified))?;
    f.claim("critic")
}

#[test]
fn critic_sees_verified_references_and_holds_changed_or_revoked_sources() -> Result<()> {
    let (f, p) = Lab::project()?;
    let source = note(&f, &p)?;
    let picture = picture(&f, &p)?;
    let document = document(&f, &p)?;
    fs::write(f.repo.join("local.txt"), "Gallery number 9")?;
    let critic = candidate(
        &f,
        &p,
        json!([picture,document,{"type":"file","id":"local.txt","full":true},{"type":"session","id":"note"}]),
        true,
    )?;
    let turn = f.h.turn(&critic, None, false)?;
    assert!(!turn.writable && turn.resume.is_none());
    for expected in [
        DOCUMENT,
        NOTE,
        "Gallery number 9",
        "User reference image 1",
        "Image 2",
    ] {
        assert!(turn.text.contains(expected), "missing {expected}");
    }
    assert!(!turn.text.contains("private worker deliberation"));
    assert!(turn.images.len() >= 3);
    assert_eq!(turn.images[0], f.h.object(s_id(&p), s(&picture, "id"))?);
    fs::write(f.repo.join("local.txt"), "Changed")?;
    assert!(f.h.turn(&critic, None, false).is_err());
    fs::write(f.repo.join("local.txt"), "Gallery number 9")?;
    let stored = f.h.object(s_id(&p), s(&document, "id"))?;
    fs::write(&stored, "Changed")?;
    assert!(f.h.turn(&critic, None, false).is_err());
    fs::write(&stored, DOCUMENT)?;
    assert!(f.h.turn(&critic, None, false).is_ok());
    f.h.write(|tx| projects::link(tx, s_id(&p), s_id(&source), false))?;
    assert!(f.h.turn(&critic, None, false).is_err());
    assert!(f.h.write(|tx| tx.list("reviews"))?.is_empty());
    Ok(())
}

#[test]
#[ignore = "Two read-only native Astra critics for synthetic, intentionally mismatched references"]
fn mismatched_references_live() -> Result<()> {
    for graphic in [true, false] {
        let (f, p) = Lab::project()?;
        let reference = if graphic {
            picture(&f, &p)?
        } else {
            document(&f, &p)?
        };
        let critic = candidate(&f, &p, json!([reference]), graphic)?;
        let turn = f.h.turn(&critic, None, false)?;
        assert!(!turn.writable && turn.resume.is_none());
        if graphic {
            assert!(turn.images.len() >= 3);
            assert_eq!(turn.images[0], f.h.object(s_id(&p), s(&reference, "id"))?);
            assert!(!turn.text.contains("two red circles"));
        } else {
            assert!(turn.text.contains(DOCUMENT));
        }
        let result = f.h.perform(&critic);
        let reports = f.h.write(|tx| tx.list("reviews"))?;
        let review = reports.last().context("Critic failed before a decision")?;
        assert_eq!(review["verdict"], "reject");
        assert!(result.is_err() && review["thread"].is_string());
        assert_eq!(review["referenceImages"], u64::from(graphic));
        assert!(review["referenceDigest"].is_string());
        let a =
            f.h.write(|tx| tx.get("attempts", s(&critic.attempt, "id")))?;
        assert_eq!(a["runtimeModel"], crate::codex::MODEL);
        assert_eq!(a["runtimeSandbox"], "read-only");
        assert_eq!(a["runtimeSelector"], "medium");
        assert!(a["usage"]["total_tokens"].as_u64().is_some_and(|v| v > 0));
        println!(
            "Read-only critic {}. Native mode {}. PID {}. Thread {}. Total tokens {}. Source digest {}.",
            a["runtimeModel"],
            a["runtimeSelector"],
            a["pid"],
            review["thread"],
            a["usage"]["total_tokens"],
            review["referenceDigest"]
        );
        let observed = format!("{} {}", review["issues"], review["observations"]).to_lowercase();
        if graphic {
            assert!(
                observed.contains("red")
                    && (observed.contains("circle")
                        || observed.contains("disc")
                        || observed.contains("disk"))
            );
        } else {
            assert!(observed.contains("midnight"));
        }
        assert!(!f.repo.join("mark.svg").exists());
        assert!(fs::read_to_string(f.repo.join("rules.txt"))?.contains("Original"));
        println!(
            "Fixture {} rejected by independent read-only critic. {} images. Identified the specific mismatch. No integration.",
            if graphic { "image" } else { "document" },
            turn.images.len()
        );
    }
    Ok(())
}

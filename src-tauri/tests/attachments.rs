use serde_json::json;
use std::fs;
use agent_workspace::Harness;
#[test]
fn imports_only_selected_content_redacts_and_checks_the_private_copy() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let h = Harness::open(&temp.path().join("profile"))?;
    let p = h.snapshot()?["projects"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = temp.path().join("crash report.log");
    fs::write(&path, "trace\npassword=privatepass\ndetail")?;
    let chip = h.import(&p, &path)?;
    assert_eq!(chip["type"], "attachment");
    assert!(!chip.to_string().contains("privatepass"));
    assert!(chip.to_string().contains("detail"));
    assert_eq!(h.import(&p, &path)?["digest"], chip["digest"]);
    fs::write(&path, "changed")?;
    assert!(h.preview(&p, &chip, "")?.to_string().contains("detail"));
    assert!(
        h.preview(
            &p,
            &json!({"type":"attachment","id":"unknown","preview":"secret"}),
            ""
        )
        .is_err()
    );
    fs::write(temp.path().join(".env"), "private")?;
    assert!(h.import(&p, &temp.path().join(".env")).is_err());
    let object = h.object(&p, chip["id"].as_str().unwrap())?;
    fs::write(&object, "tampered")?;
    assert!(h.object(&p, chip["id"].as_str().unwrap()).is_err());
    assert_eq!(fs::read_to_string(&path)?, "changed");
    Ok(())
}

fn request(
    h: &Harness,
    project: &str,
    action: serde_json::Value,
) -> anyhow::Result<serde_json::Value> {
    h.apply(serde_json::from_value(json!({
        "id":uuid::Uuid::new_v4(),"project":project,"chat":"test","branch":"main","expected":0,
        "action":action
    }))?)
}

fn restrict(h: &Harness, project: &str, scope: &str) -> anyhow::Result<()> {
    request(
        h,
        project,
        json!({"kind":"configure","target":scope,"key":"denied","value":["read"],"version":0}),
    )?;
    Ok(())
}

fn project_with_image(h: &Harness, root: &std::path::Path) -> anyhow::Result<String> {
    fs::create_dir(root)?;
    image::RgbaImage::new(2, 1).save(root.join("mark.png"))?;
    let home = &h.snapshot()?["projects"][0]["id"];
    Ok(request(
        h,
        home.as_str().unwrap(),
        json!({"kind":"addProject","root":root}),
    )?["project"]
        .as_str()
        .unwrap()
        .to_owned())
}

#[test]
fn reading_restrictions_apply_to_separate_media_requests_after_reopen() -> anyhow::Result<()> {
    for scope in ["project", "global"] {
        let temp = tempfile::tempdir()?;
        let profile = temp.path().join("user");
        let dir = temp.path().join("art");
        let h = Harness::open(&profile)?;
        let id = project_with_image(&h, &dir)?;
        let chip = h.preview(&id, &json!({"type":"file","id":"mark.png"}), "")?;
        let saved = h.import(&id, &dir.join("mark.png"))?;
        let media = h.data_url(&id, &chip)?;
        assert!(media.starts_with("data:image/png;base64,"));
        assert_eq!(media, h.data_url(&id, &saved)?);
        let key = saved["id"].as_str().unwrap();
        assert!(h.object(&id, key)?.is_file());
        restrict(&h, &id, scope)?;
        assert!(h.preview(&id, &chip, "").is_err());
        drop(h);
        let h = Harness::open(&profile)?;
        let access = [
            h.data_url(&id, &chip).is_ok(),
            h.data_url(&id, &saved).is_ok(),
            h.object(&id, key).is_ok(),
            h.import(&id, &dir.join("mark.png")).is_ok(),
            h.import(&id, &dir).is_ok(),
            h.store_file(&id, "paste.txt", "held".as_bytes()).is_ok(),
        ];
        assert_eq!(
            access, [false; 6],
            "{scope} denied reading, including retained and selected files"
        );
    }
    Ok(())
}

#[test]
fn media_requires_the_same_project_and_original_folder() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let h = Harness::open(&temp.path().join("user"))?;
    let dir = temp.path().join("first");
    let p = project_with_image(&h, &dir)?;
    let q = project_with_image(&h, &temp.path().join("second"))?;
    let chip = h.preview(&p, &json!({"type":"file","id":"mark.png"}), "")?;
    let saved = h.import(&p, &dir.join("mark.png"))?;
    let foreign = h.data_url(&q, &chip).is_ok();
    fs::rename(&dir, temp.path().join("original"))?;
    fs::create_dir(&dir)?;
    image::RgbaImage::new(1, 3).save(dir.join("mark.png"))?;
    let reads = [
        foreign,
        h.data_url(&p, &chip).is_ok(),
        h.data_url(&p, &saved).is_ok(),
    ];
    assert_eq!(reads, [false; 3]);
    assert!(
        h.data_url(&q, &json!({"type":"file","id":"mark.png","project":q}))
            .is_ok()
    );
    Ok(())
}

#[test]
fn revoked_while_reading_a_drop_does_not_create_an_attachment() -> anyhow::Result<()> {
    struct Delayed<'a> {
        h: &'a Harness,
        project: &'a str,
        sent: bool,
    }
    impl std::io::Read for Delayed<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.sent || buf.is_empty() {
                return Ok(0);
            }
            restrict(self.h, self.project, "project").unwrap();
            self.sent = true;
            buf[0] = b'a';
            Ok(1)
        }
    }
    let temp = tempfile::tempdir()?;
    let h = Harness::open(&temp.path().join("user"))?;
    let p = project_with_image(&h, &temp.path().join("art"))?;
    let start = h.snapshot()?["artifacts"].clone();
    let data = Delayed {
        h: &h,
        project: &p,
        sent: false,
    };
    let result = h.store_file(&p, "snippet.txt", data);
    assert!(
        result.is_err(),
        "An attachment was persisted after revocation"
    );
    assert_eq!(h.snapshot()?["artifacts"], start);
    Ok(())
}

#[test]
fn older_media_references_cannot_show_a_later_version_at_the_same_path() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let h = Harness::open(&temp.path().join("user"))?;
    let root = temp.path().join("art");
    let p = project_with_image(&h, &root)?;
    let file = json!({"type":"file","id":"mark.png"});
    let prior = h.preview(&p, &file, "")?;
    let attachment = h.import(&p, &root.join("mark.png"))?;
    let original = h.data_url(&p, &prior)?;
    image::RgbaImage::new(3, 3).save(root.join("mark.png"))?;
    let current = h.preview(&p, &file, "")?;
    assert_ne!(original, h.data_url(&p, &current)?);
    assert_eq!(original, h.data_url(&p, &attachment)?);
    assert!(h.data_url(&p, &prior).is_err());
    Ok(())
}

#[test]
fn keeps_only_sanitized_document_text_for_history() -> anyhow::Result<()> {
    use std::io::{Cursor, Write};
    let temp = tempfile::tempdir()?;
    let h = Harness::open(&temp.path().join("profile"))?;
    let id = h.snapshot()?["projects"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    archive.start_file("word/document.xml", options)?;
    archive.write_all(
        b"<doc><text>Lighthouse brief password=demo-doc-value Confirm daytime</text></doc>",
    )?;
    archive.start_file("docProps/core.xml", options)?;
    archive.write_all(b"<note>not for the preview</note>")?;
    let bytes = archive.finish()?.into_inner();
    let chip = h.store_file(&id, "brief.docx", bytes.as_slice())?;
    let path = h.object(&id, chip["id"].as_str().unwrap())?;
    assert!(!chip.to_string().contains("demo-doc-value"));
    assert_eq!(chip["mime"], "text/plain");
    let stored = fs::read_to_string(path)?;
    assert!(
        stored.contains("Lighthouse brief")
            && stored.contains("[redacted]")
            && stored.contains("Confirm daytime")
    );
    assert!(!stored.contains("demo-doc-value") && !stored.contains("not for the preview"));
    Ok(())
}

fn silence() -> Vec<u8> {
    let mut body = b"RIFF".to_vec();
    body.extend(1636u32.to_le_bytes());
    body.extend(b"WAVEfmt ");
    body.extend(16u32.to_le_bytes());
    body.extend(1u16.to_le_bytes());
    body.extend(1u16.to_le_bytes());
    body.extend(8000u32.to_le_bytes());
    body.extend(16000u32.to_le_bytes());
    body.extend(2u16.to_le_bytes());
    body.extend(16u16.to_le_bytes());
    body.extend(b"data");
    body.extend(1600u32.to_le_bytes());
    body.resize(1644, 0);
    body
}

#[test]
fn recording_metadata_accepts_only_the_selected_file_in_both_routes() -> anyhow::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("Studio");
    let h = Harness::open(&temp.path().join("profile"))?;
    let pid = project_with_image(&h, &root)?;
    let other = temp.path().join("private");
    fs::create_dir(&other)?;
    let sentinel = other.join("reference.wav");
    fs::write(&sentinel, silence())?;
    let _locked = fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&sentinel)?;
    let preview = |name: &str| h.preview(&pid, &json!({"type":"file","id":name}), "");
    for (name, doc) in [
        (
            "clip.wav",
            "ffconcat version 1.0\nfile '../private/reference.wav'\n",
        ),
        (
            "film.mp4",
            "#EXTM3U\n#EXTINF:1,Sample\n../private/reference.wav\n",
        ),
    ] {
        let path = root.join(name);
        fs::write(&path, doc)?;
        for result in [
            preview(name),
            h.import(&pid, &path),
            h.store_file(&pid, name, doc.as_bytes()),
        ] {
            let reason = format!("{:#}", result.unwrap_err());
            assert!(reason.contains("standalone recording"), "{reason}");
            assert!(!reason.contains("reference.wav"));
        }
    }
    let good = root.join("short sample.wav");
    fs::write(&good, silence())?;
    for response in [preview("short sample.wav")?, h.import(&pid, &good)?] {
        assert!(response.to_string().contains("pcm_s16le"));
        assert!(response.to_string().contains("8000"));
    }
    Ok(())
}

fn sample_pdf() -> Vec<u8> {
    use std::fmt::Write;
    let stream = "BT /F1 14 Tf 50 500 Td (Lighthouse report password=demo-pdf-value Confirm nighttime) Tj ET\n";
    let mut s = "%PDF-1.4\n".to_owned();
    let mut offsets = vec![];
    for (i,o) in [
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 640 800] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".into(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        format!("<< /Length {} >>\nstream\n{stream}endstream",stream.len())
    ].into_iter().enumerate(){
        offsets.push(s.len());
        writeln!(s,"{} 0 obj\n{o}\nendobj",i+1).unwrap();
    }
    let start = s.len();
    s.push_str("xref\n0 6\n0000000000 65535 f \n");
    for offset in offsets {
        writeln!(s, "{offset:010} 00000 n ").unwrap();
    }
    writeln!(
        s,
        "trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF"
    )
    .unwrap();
    s.into_bytes()
}

#[test]
fn pdf_history_never_keeps_the_unsanitized_stream() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let h = Harness::open(&temp.path().join("profile"))?;
    let id = h.snapshot()?["projects"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let bytes = sample_pdf();
    let chip = match h.store_file(&id, "notes.pdf", bytes.as_slice()) {
        Err(error)
            if std::env::var_os("PDFTOTEXT_PATH").is_none()
                && error
                    .to_string()
                    .starts_with("No compatible pdftotext installation") =>
        {
            assert!(!h.snapshot()?.to_string().contains("notes.pdf"));
            eprintln!(
                "Missing optional PDF reader correctly held without storage. Run with PDFTOTEXT_PATH for extraction."
            );
            return Ok(());
        }
        other => other?,
    };
    let stored = h.object(&id, chip["id"].as_str().unwrap())?;
    assert_eq!(chip["mime"], "text/plain");
    assert!(!chip.to_string().contains("demo-pdf-value"));
    let text = fs::read_to_string(stored)?;
    assert!(
        text.contains("Lighthouse report")
            && text.contains("Confirm nighttime")
            && text.contains("[redacted]")
    );
    assert!(!text.contains("demo-pdf-value") && !text.contains("PDF-1.4"));
    Ok(())
}

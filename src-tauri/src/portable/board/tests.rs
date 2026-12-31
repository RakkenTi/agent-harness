use super::*;

fn notebook(desk: &Desk) -> Result<String> {
    Ok(desk.snapshot(None, None)?["chat"].as_str().unwrap().into())
}

fn change(items: Value) -> Change {
    serde_json::from_value(json!({"items":items})).unwrap()
}

#[test]
fn notebook_transfers_dependencies_and_restores_checkpoints_after_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let mut desk = Desk::open(root)?;
    let chat = notebook(&desk)?;
    desk.note(&chat, "Existing notebook entry")?;
    let batch = change(json!([
        {"op":"create","source":"checklist","title":"Publish","dependencies":["@1"],
         "imported":{"version":5,"status":"complete","decision":"approve"}},
        {"op":"create","source":"checklist","title":"Confirm","checked":true,
         "imported":{"version":3,"status":"review","decision":""}}
    ]));
    let cards = desk.board(root, "local", &chat, Some(&batch))?;
    let entry = &cards.iter().find(|c| c["title"] == "Publish").unwrap()["id"];
    let dep = &cards.iter().find(|c| c["title"] == "Confirm").unwrap()["id"];
    assert!(
        cards
            .iter()
            .all(|c| c["status"] == "review" && c["decision"] == "")
    );
    let denied = change(json!([
        {"op":"approve","entry":entry,"version":1},
        {"op":"draft","entry":dep,"version":1,"note":"Must roll back"}
    ]));
    assert!(desk.board(root, "local", &chat, Some(&denied)).is_err());
    assert_eq!(desk.board(root, "local", &chat, None)?, cards);
    let checkpoint = change(json!([
        {"op":"checkpoint","entry":entry,"version":1,"checkpointName":"Baseline"},
        {"op":"approve","entry":dep,"version":1}
    ]));
    desk.board(root, "local", &chat, Some(&checkpoint))?;
    let edit =
        change(json!([{"op":"edit","entry":entry,"version":2,"title":"New","owner":"Review"}]));
    desk.board(root, "local", &chat, Some(&edit))?;
    drop(desk);

    let mut desk = Desk::open(root)?;
    assert!(desk.board(root, "local", &chat, Some(&edit)).is_err());
    let restore = change(json!([{"op":"restore","entry":entry,"version":3,
        "checkpointVersion":1,"restoreFields":["title"]}]));
    let rows = desk.board(root, "local", &chat, Some(&restore))?;
    let restored = rows.iter().find(|c| &c["id"] == entry).unwrap();
    assert_eq!(restored["title"], "Publish");
    assert_eq!(restored["owner"], "Review");
    assert_eq!(restored["dependencies"], json!([dep]));
    let branch = change(json!([{"op":"branch","entry":entry,"version":4,
        "checkpointVersion":1,"title":"Alternate"}]));
    let rows = desk.board(root, "local", &chat, Some(&branch))?;
    let copy = rows.iter().find(|c| c["title"] == "Alternate").unwrap();
    assert_eq!(copy["history"][0]["checkpoint"]["origin"], *entry);
    assert_eq!(copy["status"], "backlog");
    assert_eq!(
        desk.snapshot(Some(&chat), None)?["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    Ok(())
}

#[test]
fn links_require_canonical_authored_messages_in_scope_without_copying_text() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let mut desk = Desk::open(root)?;
    let chat = notebook(&desk)?;
    let other = desk.new_chat("local", "Other")?;
    let foreign = desk.register("other", "folder")?;
    let note = desk.append(&chat, "note", "Private local note")?;
    let question = desk.append(&chat, "user", "Private question")?;
    let answer = desk.append(&chat, "assistant", "Response")?;
    let link = |key: String, revision: i64| {
        change(json!([
            {"op":"create","source":"message","reference":key,"sourceVersion":revision}
        ]))
    };
    let attach = link(note.to_string(), note);
    assert!(desk.board(root, "local", &foreign, None).is_err());
    assert!(desk.board(root, "local", &other, Some(&attach)).is_err());
    for invalid in [
        link(answer.to_string(), answer),
        link(note.to_string(), note + 1),
        link(format!("0{note}"), note),
        change(json!([{"op":"create","source":"connector","reference":"abc"}])),
        change(json!([{"op":"create","source":"run","reference":"abc"}])),
        change(
            json!([{"op":"create","source":"manual","title":"Task","owner":"password = 'example123'"}]),
        ),
    ] {
        assert!(desk.board(root, "local", &chat, Some(&invalid)).is_err());
    }
    assert!(desk.board(root, "local", &chat, None)?.is_empty());
    desk.board(root, "local", &chat, Some(&attach))?;
    let cards = desk.board(
        root,
        "local",
        &chat,
        Some(&link(question.to_string(), question)),
    )?;
    assert_eq!(cards.len(), 2);
    assert!(!json!(cards).to_string().contains("Private"));
    assert!(desk.board(root, "local", &chat, Some(&attach)).is_err());
    assert_eq!(desk.board(root, "local", &other, None)?, cards);
    Ok(())
}

#[cfg(unix)]
#[test]
fn folder_replacement_blocks_reads_and_writes_and_keeps_history_separate() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("profile");
    let folder = dir.path().join("project");
    let moved = dir.path().join("original");
    fs::create_dir(&folder)?;
    let mut desk = Desk::open(&root)?;
    let open = |desk: &mut Desk| -> Result<(String, String)> {
        let (path, identity) = runner::folder(&folder, &root)?;
        let chat = desk.register(&path, &identity)?;
        let project = desk.snapshot(Some(&chat), None)?["project"]
            .as_str()
            .unwrap()
            .to_owned();
        Ok((project, chat))
    };
    let (project, chat) = open(&mut desk)?;
    let batch = change(json!([{"op":"create","source":"manual","title":"Old card"}]));
    let cards = desk.board(&root, &project, &chat, Some(&batch))?;
    assert!(fs::read_dir(&folder)?.next().is_none());
    fs::rename(&folder, &moved)?;
    fs::create_dir(&folder)?;
    assert!(desk.board(&root, &project, &chat, None).is_err());
    assert!(desk.board(&root, &project, &chat, Some(&batch)).is_err());
    let (new_project, new_chat) = open(&mut desk)?;
    assert_ne!(new_project, project);
    assert!(desk.board(&root, &new_project, &new_chat, None)?.is_empty());
    let stale = change(json!([{"op":"review","entry":cards[0]["id"],"version":1}]));
    assert!(
        desk.board(&root, &new_project, &new_chat, Some(&stale))
            .is_err()
    );
    fs::rename(&folder, dir.path().join("replacement"))?;
    fs::rename(&moved, &folder)?;
    assert_eq!(desk.board(&root, &project, &chat, None)?, cards);
    assert!(!desk.request(&chat, "Inspect")?.prompt.contains("Old card"));
    Ok(())
}

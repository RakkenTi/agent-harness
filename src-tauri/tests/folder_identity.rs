use anyhow::Result;
use serde_json::{Value, json};
use std::{fs, path::Path};
use agent_workspace::{Harness, policy::Operation};

fn add(h: &Harness, path: &Path) -> Result<String> {
    let home = h.snapshot()?["projects"][0]["id"].clone();
    let receipt = h.apply(serde_json::from_value(json!({
        "id": uuid::Uuid::new_v4(), "project":home, "chat":"local",
        "branch":"local", "expected":0, "action":{"kind":"addProject","root":path}
    }))?)?;
    Ok(receipt["project"].as_str().unwrap().to_owned())
}

#[test]
fn nested_registration_is_rejected_in_either_order_and_after_restart() -> Result<()> {
    for parent_first in [true, false] {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join("profile");
        let root = temp.path().join("Studio");
        let sub = root.join("Private");
        let next = temp.path().join("Studio two");
        fs::create_dir_all(&sub)?;
        fs::create_dir(&next)?;
        fs::write(sub.join("inside.txt"), "fixture")?;
        let (first, second) = if parent_first {
            (&root, &sub)
        } else {
            (&sub, &root)
        };
        let h = Harness::open(&home)?;
        let pid = add(&h, first)?;
        h.index(&pid)?;
        assert!(
            add(&h, second).is_err(),
            "overlap accepted, parent first {parent_first}"
        );
        let peer = add(&h, &next)?;
        h.apply(serde_json::from_value(json!({"id":uuid::Uuid::new_v4(),"project":pid,"chat":"local","branch":"local","expected":0,
          "action":{"kind":"configure","target":"project","key":"denied","value":["read"],"version":0}}))?)?;
        drop(h);
        let h = Harness::open(&home)?;
        assert!(add(&h, second).is_err());
        assert!(h.search(&pid, "inside", 12).is_err());
        assert!(h.import(&peer, &sub.join("inside.txt")).is_err());
        assert!(h.import(&peer, &root).is_err());
        assert!(h.require(&peer, Operation::Read, false).is_ok());
        assert_eq!(add(&h, first)?, pid);
    }
    Ok(())
}

#[test]
fn renamed_directory_does_not_pass_existing_project_approvals_to_a_replacement() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    let repo = temp.path().join("original project");
    let moved = temp.path().join("temporarily disconnected");
    let unrelated = temp.path().join("other project");
    fs::create_dir(&repo)?;
    fs::create_dir(&unrelated)?;
    let h = Harness::open(&profile)?;
    let project = add(&h, &repo)?;
    let other = add(&h, &unrelated)?;
    h.set_trust(&project, 1, true)?;
    h.set_trust(&other, 1, true)?;
    assert!(h.require(&project, Operation::Terminal, true).is_ok());
    fs::write(repo.join("readme.md"), "tracked text")?;
    h.index(&project)?;
    h.apply(serde_json::from_value(json!({
        "id": uuid::Uuid::new_v4(), "project":project, "chat":"original-chat",
        "branch":"original-branch","expected":0,
        "action":{"kind":"draft","text":"Keep the original draft","attachments":[],"selection":[0,4],"stamp":7}
    }))?)?;
    drop(h);
    fs::rename(&repo, &moved)?;
    fs::create_dir(&repo)?;
    fs::write(repo.join("readme.md"), "replacement contents")?;

    let h = Harness::open(&profile)?;
    for op in [
        Operation::Read,
        Operation::Terminal,
        Operation::IsolatedEdit,
        Operation::Integrate,
        Operation::Push,
        Operation::ConnectorWrite,
    ] {
        assert!(
            h.require(&project, op, true).is_err(),
            "{op:?} followed the replacement"
        );
    }
    let chip = json!({"type":"file","id":"readme.md"});
    assert!(h.preview(&project, &chip, "").is_err());
    assert!(h.index(&project).is_err());
    assert!(h.set_trust(&project, 2, true).is_err());
    assert!(h.require(&other, Operation::Terminal, true).is_ok());
    // A fresh user selection of new contents gets its own namespace.
    let replacement = add(&h, &repo)?;
    assert_ne!(project, replacement);
    assert_eq!(h.project(&replacement)?["trusted"], Value::Bool(false));
    assert!(h.require(&replacement, Operation::Terminal, true).is_err());
    assert!(
        h.preview(&replacement, &chip, "")?["preview"]
            .as_str()
            .unwrap()
            .contains("replacement")
    );
    assert_eq!(add(&h, &repo)?, replacement);
    let rows = h.snapshot()?["drafts"].as_array().unwrap().clone();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["project"], project);
    assert_eq!(rows[0]["text"], "Keep the original draft");
    let original_chip = json!({"type":"file","id":"readme.md","project":project});
    assert!(h.preview(&replacement, &original_chip, "").is_err());
    h.set_trust(&project, 2, false)?;
    fs::rename(&repo, temp.path().join("later project"))?;
    fs::rename(&moved, &repo)?;
    assert_eq!(add(&h, &repo)?, project);
    assert!(
        h.preview(&project, &chip, "")?["preview"]
            .as_str()
            .unwrap()
            .contains("tracked text")
    );
    assert!(h.require(&project, Operation::Terminal, true).is_err());
    assert!(h.require(&replacement, Operation::Read, true).is_err());
    drop(h);
    let h = Harness::open(&profile)?;
    assert_eq!(h.snapshot()?["drafts"][0]["project"], project);
    assert_eq!(h.snapshot()?["drafts"][0]["selection"], json!([0, 4]));
    assert_eq!(h.preview(&project, &original_chip, "")?["project"], project);
    Ok(())
}

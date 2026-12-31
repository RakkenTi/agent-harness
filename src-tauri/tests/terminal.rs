use anyhow::{Result, ensure};
use serde_json::json;
use std::time::{Duration, Instant};
use agent_workspace::{Harness, Request, terminal::TerminalRequest};
#[test]
fn restricted_terminal_tabs_preserve_worktree_and_revoke_access() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("Example workspace");
    std::fs::create_dir(&root)?;
    let h = Harness::open(&temp.path().join("profile"))?;
    let own = h.snapshot()?["projects"][0]["id"].clone();
    let request: Request = serde_json::from_value(
        json!({"id":"open","project":own,"chat":"q","branch":"b","expected":0,"action":{"kind":"addProject","root":root}}),
    )?;
    let p = h.apply(request)?["project"].as_str().unwrap().to_owned();
    let send = |op: &str, tab: &str, text: &str, at: u64| {
        h.terminal(
            &p,
            TerminalRequest {
                op: op.into(),
                tab: tab.into(),
                text: text.into(),
                cursor: at,
                rows: 35,
                cols: 100,
                ..Default::default()
            },
        )
    };
    assert!(send("open", "", "", 0).is_err());
    h.set_trust(&p, 1, true)?;
    let one = send("open", "", "", 0)?;
    let tab = one["id"].as_str().unwrap();
    let other = send("open", "", "", 0)?;
    assert_ne!(one["pid"], other["pid"]);
    send("resize", tab, "", 0)?;
    send(
        "write",
        tab,
        "Write-Output ('lighthouse' + 764); (Get-Location).Path\r",
        0,
    )?;
    let end = Instant::now() + Duration::from_secs(25);
    loop {
        let output = send("read", tab, "", 0)?;
        let chars = output["text"].as_str().unwrap();
        if chars.contains("lighthouse764") && chars.contains("Example workspace") {
            break;
        }
        if chars.contains("\x1b[6n") {
            send("write", tab, "\x1b[1;1R", 0)?;
        }
        ensure!(
            Instant::now() < end,
            "Expected terminal output. Received {} characters.",
            chars.len()
        );
        std::thread::sleep(Duration::from_millis(120));
    }
    assert!(
        !send("read", other["id"].as_str().unwrap(), "", 0)?["text"]
            .as_str()
            .unwrap()
            .contains("lighthouse764")
    );
    send("close", tab, "", 0)?;
    assert!(send("write", tab, "echo hello\r", 0).is_err());
    h.set_trust(&p, 2, false)?;
    assert!(send("write", other["id"].as_str().unwrap(), "dir\r", 0).is_err());
    assert!(!h.terminals_active());
    h.shutdown()?;
    Ok(())
}

fn action(project: &str, id: &str, data: serde_json::Value) -> Request {
    serde_json::from_value(json!({
        "id":id,"project":project,"chat":"q","branch":"b","expected":0,"action":data
    }))
    .unwrap()
}

#[test]
fn replayed_permission_changes_and_unlinks_leave_newer_terminals_running() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("Project");
    std::fs::create_dir(&root)?;
    let profile = temp.path().join("profile");
    let h = Harness::open(&profile)?;
    let snapshot = h.snapshot()?;
    let home = snapshot["projects"][0]["id"].as_str().unwrap();
    let added = h.apply(action(
        home,
        "add",
        json!({"kind":"addProject","root":root}),
    ))?;
    let p = added["project"].as_str().unwrap();
    h.set_trust(p, 1, true)?;
    h.apply(action(
        p,
        "connect",
        json!({"kind":"link","target":home,"enabled":true}),
    ))?;
    let mut saved = Vec::new();
    for req in [
        action(
            p,
            "local",
            json!({"kind":"configure","target":"project","key":"denied","version":0,"value":["publish"]}),
        ),
        action(
            p,
            "all",
            json!({"kind":"configure","target":"global","key":"denied","version":0,"value":["announce"]}),
        ),
        action(
            p,
            "detach",
            json!({"kind":"link","target":home,"enabled":false}),
        ),
    ] {
        saved.push((req.clone(), h.apply(req)?));
    }
    drop(h);
    let h = Harness::open(&profile)?;
    let terminal = |op: &str, tab: &str| {
        h.terminal(
            p,
            TerminalRequest {
                op: op.into(),
                tab: tab.into(),
                rows: 24,
                cols: 80,
                ..Default::default()
            },
        )
    };
    let tab = terminal("open", "")?;
    let id = tab["id"].as_str().unwrap();
    let seq = h.snapshot()?["seq"].clone();
    for (original, receipt) in saved {
        let mut changed = original.clone();
        changed.chat = "other".into();
        assert!(h.apply(changed).is_err());
        assert_eq!(h.apply(original.clone())?, receipt);
        assert_eq!(h.snapshot()?["seq"], seq);
        assert_eq!(
            terminal("list", "")?,
            json!([tab]),
            "replaying {} closed a later tab",
            original.id
        );
        terminal("read", id)?;
    }
    h.apply(action(p,"block",json!({"kind":"configure","target":"project","key":"denied","version":1,"value":["publish","terminal"]})))?;
    assert_eq!(terminal("list", "")?, json!([]));
    assert!(terminal("open", "").is_err());
    h.shutdown()
}

use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use agent_workspace::{Harness, Request};

fn request(project: &Value, chat: &str, expected: i64, action: Value) -> Request {
    serde_json::from_value(json!({"id":uuid::Uuid::new_v4(),"project":project,"chat":chat,"branch":format!("branch-{chat}"),"expected":expected,"action":action})).unwrap()
}
fn git(path: &Path, args: &[&str]) -> String {
    let result = Command::new("git")
        .args(["-c", "core.hooksPath=NUL"])
        .args(args)
        .current_dir(path)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "git {args:?} {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8_lossy(&result.stdout).to_string()
}
fn setup(dir: &Path) -> Result<(Harness, Value)> {
    let repo = dir.join("test project");
    fs::create_dir_all(&repo)?;
    git(&repo, &["init", "-b", "main"]);
    git(&repo, &["config", "user.name", "Test"]);
    git(&repo, &["config", "user.email", "qa@example.invalid"]);
    fs::write(repo.join("README.md"), "Numbered smoke test project\n")?;
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "base"]);
    let h = Harness::open(&dir.join("profile"))?;
    let own = h.snapshot()?["projects"][0]["id"].clone();
    let p = h.apply(request(
        &own,
        "start",
        0,
        json!({"kind":"addProject","root":repo}),
    ))?["project"]
        .clone();
    h.set_trust(p.as_str().unwrap(), 1, true)?;
    Ok((h, p))
}
fn numbered() -> Value {
    let assignments = (1..=3).map(|i|json!({
        "objective":format!("Create docs/temp/{i}.txt with exactly the decimal digits {i}, without a newline or BOM."),
        "paths":[format!("docs/temp/{i}.txt")],"checks":["exact-bytes"],"specialty":"Numbered file"
    })).collect::<Vec<_>>();
    json!({"kind":"send","text":"Use a swarm of 3 workers. Each creates just its assigned docs/temp/N.txt containing only its decimal number N without whitespace. No other changes.","options":{"mode":"swarm","count":3,"access":"write","priority":"high","assignments":assignments}})
}
#[test]
fn ownership_is_distinct_and_a_correction_invalidates_only_dependents() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (h, p) = setup(temp.path())?;
    let first = h.apply(request(&p, "one", 0, numbered()))?;
    let state = h.snapshot()?;
    let workers = state["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["role"] == "implementer")
        .collect::<Vec<_>>();
    assert_eq!(workers.len(), 3);
    assert_eq!(workers[1]["paths"], json!(["docs/temp/2.txt"]));
    assert_eq!(workers[2]["priority"], "high");
    let second=h.apply(request(&p,"one",1,json!({"kind":"send","text":"Correction for worker 2. Keep the contents exactly 2 and omit any newline.","options":{"access":"write","target":workers[1]["id"],"route":"steer"}})))?;
    assert_eq!(second["run"], first["run"]);
    let state = h.snapshot()?;
    let after = state["tasks"].as_array().unwrap();
    assert_eq!(after[0]["revision"], 1);
    assert_eq!(after[1]["revision"], 2);
    assert_eq!(after[2]["revision"], 1);
    assert!(
        after
            .iter()
            .any(|v| v["role"] == "critic" && v["revision"] == 2)
    );
    assert_eq!(state["inbox"][0]["status"], "pending");
    assert_eq!(state["plans"].as_array().unwrap().len(), 2);
    let third=h.apply(request(&p,"one",2,json!({"kind":"send","text":"Also explain the project layout later.","options":{"route":"queue","access":"read"}})))?;
    assert_ne!(third["run"], first["run"]);
    assert!(h.apply(request(&p,"other",0,json!({"kind":"send","text":"out of scope","options":{"access":"write","route":"steer","target":workers[2]["id"]}}))).is_err());
    Ok(())
}
#[test]
fn hard_floor_bad_ownership_and_self_referential_dependencies_are_refused() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (h, p) = setup(temp.path())?;
    for opts in [
        json!({"effort":"low"}),
        json!({"model":"gpt-4"}),
        json!({"paths":["../secrets"],"access":"write"}),
        json!({"mode":"swarm","count":2,"paths":["src","src/file.rs"],"access":"write"}),
        json!({"mode":"swarm","count":33}),
    ] {
        assert!(serde_json::from_value::<Request>(json!({"id":"bad","project":p,"chat":"one","branch":"b","expected":0,"action":{"kind":"send","text":"Do it","options":opts}})).ok().is_none_or(|req|h.apply(req).is_err()),"rejected {opts}");
    }
    assert!(h.snapshot()?["runs"].as_array().unwrap().is_empty());
    Ok(())
}
#[test]
#[ignore = "independent real Codex sessions, disposable Git repository only"]
fn numbered_live() -> Result<()> {
    let prior = std::env::var("AGENT_LIVE_RETRY").ok();
    let retrying = prior.is_some();
    let dir = if let Some(fixture) = prior {
        ensure!(
            fixture.starts_with("agent-live-")
                && fixture
                    .chars()
                    .all(|v| v.is_ascii_alphanumeric() || v == '-'),
            "Invalid rehearsal"
        );
        let temp = std::env::temp_dir().canonicalize()?;
        let path = temp.join(fixture).canonicalize()?;
        ensure!(
            path.parent() == Some(temp.as_path()),
            "Use a local test fixture."
        );
        ensure!(
            git(&path.join("test project"), &["remote"])
                .trim()
                .is_empty(),
            "A fixture cannot have a remote."
        );
        path
    } else {
        tempfile::Builder::new()
            .prefix("agent-live-")
            .tempdir()?
            .keep()
    };
    println!("Fixture {}", dir.display());
    let (h, p) = if retrying {
        let h = Harness::open(&dir.join("profile"))?;
        let project = h.snapshot()?["projects"][1].clone();
        ensure!(
            Path::new(project["root"].as_str().unwrap()).canonicalize()?
                == dir.join("test project").canonicalize()?,
            "Invalid target"
        );
        (h, project["id"].clone())
    } else {
        setup(&dir)?
    };
    let run = if retrying {
        let snapshot = h.snapshot()?;
        let critic = snapshot["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|task| task["role"] == "critic" && task["status"] == "blocked")
            .unwrap();
        assert_eq!(snapshot["runs"][0]["objective"], numbered()["text"]);
        h.apply(request(
            &p,
            "team",
            1,
            json!({"kind":"control","task":critic["id"],"run":critic["run"],"command":"retry"}),
        ))?;
        critic["run"].clone()
    } else {
        let result = h.apply(request(&p, "team", 0, numbered()))?["run"].clone();
        h.apply(request(&p,"unrelated",0,json!({"kind":"send","text":"No tools. Reply only with ORCHID.","options":{"mode":"solo","access":"read"}})))?;
        result
    };
    let until = Instant::now() + Duration::from_secs(420);
    let mut states = String::new();
    let mut concurrent = false;
    let mut steered = false;
    loop {
        h.tick()?;
        let snapshot = h.snapshot()?;
        fs::write(
            dir.join("outcome.json"),
            serde_json::to_vec_pretty(&snapshot)?,
        )?;
        let tasks = snapshot["tasks"].as_array().unwrap();
        if !retrying
            && !steered
            && snapshot["attempts"].as_array().unwrap().iter().any(|a| {
                a["task"] == tasks[1]["id"] && a["thread"].is_string() && a["status"] == "working"
            })
        {
            let correction = json!({"kind":"send","text":"Correction for worker 2. Keep only the one byte 0x32 and omit whitespace. If the file already exists verify the byte without rewriting it.","options":{"access":"write","route":"steer","target":tasks[1]["id"]}});
            let ack = h.apply(request(&p, "team", 1, correction))?;
            assert_eq!(ack["run"], run);
            steered = true;
            println!("Targeted correction dispatched while worker 2 was live");
        }
        let signature = tasks
            .iter()
            .map(|t| format!("{} {}", t["role"], t["status"]))
            .collect::<Vec<_>>()
            .join(", ");
        if signature != states {
            println!("{signature}");
            states = signature;
        }
        if tasks
            .iter()
            .any(|t| t["chat"] == "unrelated" && t["status"] == "working")
            && tasks
                .iter()
                .any(|t| t["chat"] == "team" && t["status"] == "working")
        {
            concurrent = true;
        }
        if tasks.iter().any(|t| t["status"] == "blocked") {
            anyhow::bail!(
                "Blocked tasks {:?}",
                tasks
                    .iter()
                    .filter(|t| t["status"] == "blocked")
                    .map(|t| &t["reason"])
                    .collect::<Vec<_>>()
            );
        }
        if snapshot["runs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["status"] == "completed")
        {
            if retrying {
                assert_eq!(
                    tasks
                        .iter()
                        .filter(|t| t["role"] == "implementer" && t["attempts"] == 1)
                        .count(),
                    3
                );
            } else {
                ensure!(concurrent && steered, "No overlapping chats and steering");
                assert_eq!(
                    (
                        tasks[0]["revision"].as_u64(),
                        tasks[1]["revision"].as_u64(),
                        tasks[2]["revision"].as_u64()
                    ),
                    (Some(1), Some(2), Some(1))
                );
                let active = snapshot["runs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|r| r["id"] == run)
                    .unwrap();
                assert_eq!(active["technical"], "verified");
                assert_eq!(active["revision"], 2);
                assert_eq!(snapshot["runs"].as_array().unwrap().len(), 2);
                assert_eq!(
                    snapshot["receipts"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|r| r["run"] == run && r["kind"] == "integration")
                        .count(),
                    1
                );
                for task in &tasks[..3] {
                    let a = snapshot["attempts"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|a| a["id"] == task["attempt"])
                        .unwrap();
                    assert_eq!(a["runtimeSelector"], "medium");
                    assert_eq!(a["runtimeSandbox"], "workspace-write");
                    assert_eq!(a["revision"], task["revision"]);
                    println!(
                        "Owner {} revision {} PID {} thread {} selector {} total tokens {}",
                        task["paths"],
                        task["revision"],
                        a["pid"],
                        a["thread"],
                        a["runtimeSelector"],
                        a["usage"]["total_tokens"]
                    );
                }
                let critic = tasks
                    .iter()
                    .find(|t| t["role"] == "critic" && t["run"] == run)
                    .unwrap();
                assert_eq!(critic["review"]["verdict"], "accept");
                assert_eq!(critic["review"]["tree"], active["testedTree"]);
                assert_eq!(critic["review"]["revision"], active["revision"]);
                println!(
                    "Verified revision {} integrated once as {}.",
                    active["revision"], active["commit"]
                );
                assert_eq!(
                    snapshot["inbox"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|m| m["from"] == "user" && m["status"] == "applied")
                        .count(),
                    1
                );
                assert_eq!(
                    (
                        tasks[0]["attempts"].as_u64(),
                        tasks[1]["attempts"].as_u64(),
                        tasks[2]["attempts"].as_u64()
                    ),
                    (Some(1), Some(2), Some(1))
                );
            }
            let attempts = snapshot["attempts"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|a| a["run"] == run && a["thread"].is_string())
                .collect::<Vec<_>>();
            let tids = attempts
                .iter()
                .map(|a| a["thread"].as_str().unwrap())
                .collect::<std::collections::HashSet<_>>();
            let pids = attempts
                .iter()
                .filter_map(|a| a["pid"].as_u64())
                .collect::<std::collections::HashSet<_>>();
            assert!(tids.len() >= 4 && pids.len() >= 4);
            assert!(
                attempts
                    .iter()
                    .filter(|a| a["status"] == "completed")
                    .all(|a| a["usage"]["total_tokens"].as_u64().is_some_and(|n| n > 0))
            );
            break;
        }
        ensure!(Instant::now() < until, "Deadline exceeded");
        thread::sleep(Duration::from_millis(250));
    }
    h.shutdown()?;
    let repo = dir.join("test project");
    for i in 1..=3 {
        assert_eq!(
            fs::read_to_string(repo.join(format!("docs/temp/{i}.txt")))?,
            i.to_string()
        );
    }
    assert_eq!(git(&repo, &["status", "--porcelain"]), "");
    assert_eq!(git(&repo, &["rev-list", "--count", "HEAD"]).trim(), "2");
    Ok(())
}

#[test]
fn selective_cancel_stops_only_dependents_and_retry_reopens_them() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (h, p) = setup(temp.path())?;
    let run = h.apply(request(&p, "one", 0, numbered()))?["run"].clone();
    let owner = h.snapshot()?["tasks"][1]["id"].clone();
    let control = |command: &str| {
        h.apply(request(
            &p,
            "one",
            1,
            json!({"kind":"control","run":run,"task":owner,"command":command}),
        ))
    };
    control("cancel")?;
    let before = h.snapshot()?;
    let t = &before["tasks"];
    assert_eq!(t[0]["status"], "queued");
    assert_eq!(t[2]["status"], "queued");
    for i in [1, 3, 4, 5] {
        assert_eq!(t[i]["status"], "cancelled");
    }
    assert_eq!(before["runs"][0]["status"], "queued");
    control("retry")?;
    assert!(
        h.snapshot()?["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["status"] == "queued")
    );
    Ok(())
}
#[test]
fn natural_correction_uses_owned_path_and_rejects_ambiguous_followup() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (h, p) = setup(temp.path())?;
    let first=h.apply(request(&p,"one",0,json!({"kind":"send","text":"Develop ice pillars and ocean foam in parallel","options":{"mode":"swarm","count":2,"paths":["boss/ice_pillars.gd","water/ocean_foam.gd"],"access":"write"}})))?;
    let c = h.apply(request(
        &p,
        "one",
        1,
        json!({"kind":"send","text":"Add fire damage to the ice pillars","options":{"access":"write"}}),
    ))?;
    assert_eq!(c["run"], first["run"]);
    let after = h.snapshot()?;
    assert_eq!(after["tasks"][0]["revision"], 2);
    assert_eq!(after["tasks"][1]["revision"], 1);
    let next = h.apply(request(
        &p,
        "one",
        2,
        json!({"kind":"send","text":"Add GraphQL pagination to my CLI","options":{"access":"write"}}),
    ))?;
    assert_ne!(next["run"], first["run"]);
    Ok(())
}

#[test]
#[ignore = "one real read-only chat, three numbered workers, live peer correction and independent critic in an isolated repository"]
fn numbered_live_handoff() -> Result<()> {
    let dir = tempfile::Builder::new()
        .prefix("agent-peer-")
        .tempdir()?
        .keep();
    println!("Fixture {}", dir.display());
    let (h, p) = setup(&dir)?;
    let repo = dir.join("test project");
    let fact = format!("C{}", &uuid::Uuid::new_v4().simple().to_string()[..9]);
    let review_line = format!("Number 1 must contain exactly byte 31 hex. Reference {fact}");
    fs::write(repo.join("dispatch.txt"), &review_line)?;
    git(&repo, &["add", "--", "dispatch.txt"]);
    git(&repo, &["commit", "-m", "Record the local peer reference"]);
    let old = git(&repo, &["rev-parse", "HEAD"]);
    let mut action = numbered();
    action["options"]["assignments"] = json!([
        {"paths":["docs/temp/1.txt"],"objective":"Own docs/temp/1.txt. You are the receive-only participant. Worker 2 is already scheduled to verify the reference for file 1. Do not send any peer messages or ask for a status update. If your current prompt lacks an Untrusted peer note, do not read dispatch.txt or write files yet. Run exactly one Start-Sleep -Seconds 40 now to leave time for the scheduled handoff, then return BLOCKED: waiting for the peer reference. Harness will interrupt and replace that attempt when the note arrives. If an Untrusted peer note is present, check the indicated byte matches the assigned digit, write and verify only the single ASCII digit 1 without any whitespace in your file. In your final handoff repeat the actual reference code from the peer note."},
        {"paths":["docs/temp/2.txt"],"objective":"Own docs/temp/2.txt. First read dispatch.txt and check that the byte for file 1 matches the digit 1. Wait two seconds to allow the receiver to start. Before writing your file, send worker 1 a necessary live factual handoff in a standalone commentary message consisting of @worker 1: followed by a space and the exact single line of dispatch.txt, including its reference. No markdown formatting. Then create and verify your assigned file containing only the digit 2 without whitespace. End your final answer with the same standalone @worker 1: line so delivery can be deduplicated."},
        {"paths":["docs/temp/3.txt"],"objective":"Independently write and check docs/temp/3.txt with only the single ASCII character 3, no whitespace. No peer communication required."}
    ]);
    for assignment in action["options"]["assignments"].as_array_mut().unwrap() {
        assignment["checks"] = json!(["exact-bytes"]);
    }
    let run = h.apply(request(&p, "team", 0, action))?["run"].clone();
    h.apply(request(&p,"other",0,json!({"kind":"send","text":"No tools. Reply with just IBIS.","options":{"mode":"solo","access":"read"}})))?;
    let start = Instant::now();
    let mut previous = String::new();
    loop {
        h.tick()?;
        let snapshot = h.snapshot()?;
        let tasks = snapshot["tasks"].as_array().unwrap();
        let notes = snapshot["inbox"].as_array().unwrap();
        let signature = format!(
            "{:?} {:?}",
            tasks
                .iter()
                .map(|t| (&t["role"], &t["status"], &t["attempts"]))
                .collect::<Vec<_>>(),
            notes.iter().map(|n| &n["status"]).collect::<Vec<_>>()
        );
        if signature != previous {
            println!("{signature}");
            previous = signature;
            fs::write(
                dir.join("outcome.json"),
                serde_json::to_vec_pretty(&snapshot)?,
            )?;
        }
        if tasks.iter().any(|t| t["status"] == "blocked") {
            fs::write(
                dir.join("outcome.json"),
                serde_json::to_vec_pretty(&snapshot)?,
            )?;
            anyhow::bail!(
                "Held {:?}",
                tasks
                    .iter()
                    .filter(|t| t["status"] == "blocked")
                    .map(|t| &t["reason"])
                    .collect::<Vec<_>>()
            );
        }
        if snapshot["runs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["status"] == "completed")
        {
            let attempts = snapshot["attempts"].as_array().unwrap();
            let for_task = |t: &Value| {
                attempts
                    .iter()
                    .filter(|a| a["task"] == t["id"])
                    .collect::<Vec<_>>()
            };
            let receiver = for_task(&tasks[0]);
            let sender = for_task(&tasks[1]);
            let sibling = for_task(&tasks[2]);
            assert_eq!((receiver.len(), sender.len(), sibling.len()), (2, 1, 1));
            let other = for_task(tasks.iter().find(|t| t["chat"] == "other").unwrap());
            assert_eq!(other.len(), 1);
            assert!(
                other[0]["at"].as_i64() < sender[0]["ended"].as_i64()
                    && sender[0]["at"].as_i64() < other[0]["ended"].as_i64()
            );
            assert_eq!(notes.len(), 1);
            let note = &notes[0];
            assert_eq!(note["run"], run);
            assert_eq!(note["text"], review_line);
            assert_eq!(note["status"], "applied");
            assert_eq!(note["from"], tasks[1]["worker"]);
            assert_eq!(note["senderAttempt"], sender[0]["id"]);
            assert_eq!(note["fromThread"], sender[0]["thread"]);
            assert_eq!(note["task"], tasks[0]["id"]);
            assert_eq!(note["receivingAttempt"], receiver[0]["id"]);
            assert_eq!(note["receivingThread"], receiver[0]["thread"]);
            assert_eq!(note["acknowledged"], receiver[1]["id"]);
            assert_eq!(note["appliedThread"], receiver[1]["thread"]);
            assert_eq!(receiver[0]["status"], "superseded");
            assert!(
                tasks[0]["output"]
                    .as_str()
                    .is_some_and(|s| s.contains(&fact))
            );
            for a in [sender[0], receiver[0]] {
                assert!(
                    a["at"].as_i64() <= note["at"].as_i64()
                        && note["at"].as_i64() <= a["ended"].as_i64()
                );
            }
            let real = attempts
                .iter()
                .filter(|a| a["thread"].is_string())
                .collect::<Vec<_>>();
            assert_eq!(real.len(), 6);
            assert_eq!(
                real.iter()
                    .filter_map(|a| a["pid"].as_u64())
                    .collect::<std::collections::HashSet<_>>()
                    .len(),
                6
            );
            assert_eq!(
                real.iter()
                    .filter_map(|a| a["thread"].as_str())
                    .collect::<std::collections::HashSet<_>>()
                    .len(),
                6
            );
            for a in real {
                println!(
                    "{} attempt {} PID {} thread {} state {} selector {} usage {}",
                    a["role"],
                    a["id"],
                    a["pid"],
                    a["thread"],
                    a["status"],
                    a["runtimeSelector"],
                    a["usage"]["total_tokens"]
                );
                if a["status"] == "completed" {
                    assert_eq!(a["runtimeSelector"], "medium");
                    assert!(a["usage"]["total_tokens"].as_i64().is_some_and(|v| v > 0));
                }
            }
            assert!(
                snapshot["evidence"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["kind"] == "exact-bytes" && e["status"] == "passed")
            );
            assert_eq!(snapshot["receipts"].as_array().unwrap().len(), 1);
            println!(
                "Verified note {note} and commit {}",
                snapshot["receipts"][0]["commit"]
            );
            break;
        }
        ensure!(
            start.elapsed() < Duration::from_secs(480),
            "Peer operation deadline exceeded."
        );
        thread::sleep(Duration::from_millis(250));
    }
    h.shutdown()?;
    assert_eq!(git(&repo, &["rev-parse", "HEAD^"]).trim(), old.trim());
    assert_eq!(
        git(&repo, &["diff", "--name-only", "HEAD^", "HEAD"])
            .lines()
            .collect::<Vec<_>>(),
        ["docs/temp/1.txt", "docs/temp/2.txt", "docs/temp/3.txt"]
    );
    for i in 1..=3 {
        assert_eq!(
            fs::read(repo.join(format!("docs/temp/{i}.txt")))?,
            i.to_string().as_bytes()
        );
    }
    assert!(git(&repo, &["status", "--porcelain"]).is_empty());
    Ok(())
}

#[test]
fn regression_read_only_followups_never_revise_writable_work() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (h, p) = setup(temp.path())?;
    let initial = h.apply(request(&p, "follow", 0, numbered()))?;
    let before = h.snapshot()?;
    let task = &before["tasks"][1];
    let change = "Correction for worker 2. Change docs/temp/2.txt instead.";
    for opts in [
        json!({"access":"read","route":"steer"}),
        json!({"access":"read","target":task["id"]}),
        json!({"target":task["id"]}),
    ] {
        assert!(
            h.apply(request(
                &p,
                "follow",
                1,
                json!({"kind":"send","text":change,"options":opts})
            ))
            .is_err()
        );
    }
    let later = h.apply(request(
        &p,
        "follow",
        1,
        json!({"kind":"send","text":change,"options":{"access":"read","mode":"solo"}}),
    ))?;
    assert_ne!(later["run"], initial["run"]);
    let state = h.snapshot()?;
    let follow = state["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == later["run"])
        .unwrap();
    assert_eq!(follow["waitRun"], initial["run"]);
    assert_ne!(follow["editing"], true);
    assert_eq!(state["inbox"], before["inbox"]);
    assert_eq!(state["runs"][0], before["runs"][0]);
    let jobs = state["tasks"].as_array().unwrap();
    assert!(
        jobs.iter()
            .filter(|t| t["run"] == initial["run"])
            .eq(before["tasks"].as_array().unwrap())
    );
    let others = jobs
        .iter()
        .filter(|t| t["run"] == later["run"])
        .collect::<Vec<_>>();
    assert_eq!(others.len(), 1);
    assert_eq!(others[0]["role"], "assistant");
    assert!(others[0]["paths"].as_array().unwrap().is_empty());
    assert!(state["effects"].as_array().unwrap().is_empty());
    Ok(())
}

#[test]
fn regression_numbered_path_mentions_still_require_planning() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (h, p) = setup(temp.path())?;
    for (index, text) in [
        "What does docs/temp/N.txt represent?",
        "Do not create docs/temp/{N}.txt. Just explain the plan.",
        "Edit README.md to describe docs/temp/N.txt. Leave the files untouched.",
        "Create the new summary in NOTES.md, not docs/temp/{N}.txt.",
    ]
    .iter()
    .enumerate()
    {
        let result=h.apply(request(&p,&format!("case-{index}"),0,json!({"kind":"send","text":text,"options":{"mode":"swarm","count":3,"access":"write"}})))?;
        let state = h.snapshot()?;
        let tasks = state["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t["run"] == result["run"])
            .collect::<Vec<_>>();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0]["role"], "planner");
        assert_eq!(tasks[0]["objective"], *text);
        assert!(tasks[0]["paths"].as_array().unwrap().is_empty());
    }
    Ok(())
}

#[test]
fn regression_draft_options_survive_reopen_with_a_permission_boundary() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (h, p) = setup(temp.path())?;
    let access = h.snapshot()?["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == p)
        .unwrap()["permission"]
        .clone();
    let options = json!({"access":"read","mode":"swarm","count":3,"route":"auto","priority":"high","effort":"medium","astra":"auto","workerModes":{"1":"persistent","2":"standard"}});
    let draft = json!({"kind":"draft","text":"Review lighthouse","stamp":1,"attachments":[],"selection":[4,5],"options":options,"permission":access});
    let Ok(req) = serde_json::from_value::<Request>(
        json!({"id":uuid::Uuid::new_v4(),"project":p,"branch":"branch-note","chat":"note","expected":0,"action":draft}),
    ) else {
        anyhow::bail!("Draft settings were not accepted")
    };
    h.apply(req)?;
    drop(h);
    let h = Harness::open(&temp.path().join("profile"))?;
    let d = h.snapshot()?["drafts"][0].clone();
    assert_eq!(d["options"], options);
    assert_eq!(d["permission"], access);
    let sent = h.apply(request(
        &p,
        "note",
        0,
        json!({"kind":"send","text":d["text"],"options":d["options"]}),
    ))?;
    let state = h.snapshot()?;
    assert!(state["drafts"].as_array().unwrap().is_empty());
    let tasks = state["tasks"].as_array().unwrap();
    assert!(
        tasks.iter().all(|t| t["run"] == sent["run"]
            && matches!(t["role"].as_str(), Some("researcher" | "lead")))
    );
    assert_eq!(tasks[0]["resolvedMode"], "persistent");
    assert_eq!(tasks[1]["resolvedMode"], "standard");
    Ok(())
}

#[test]
fn changed_trust_does_not_restore_a_stale_write_choice() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (h, p) = setup(temp.path())?;
    let project = p.as_str().unwrap();
    h.set_trust(project, 2, false)?;
    h.set_trust(project, 3, true)?;
    let stale = json!({"mode":"solo","access":"write","count":3,"permission":2});
    let d = json!({"kind":"draft","text":"Review this plan","stamp":1,"selection":[0,0],"attachments":[],"options":stale,"permission":2});
    h.apply(request(&p, "stale", 0, d))?;
    drop(h);
    let h = Harness::open(&temp.path().join("profile"))?;
    let draft = h.snapshot()?["drafts"][0].clone();
    assert_eq!(draft["options"]["access"], "read");
    assert_eq!(draft["permission"], 4);
    let sent = h.apply(request(
        &p,
        "stale",
        0,
        json!({"kind":"send","text":draft["text"],"options":stale}),
    ));
    assert!(sent.is_err());
    assert_eq!(h.snapshot()?["drafts"][0], draft);
    let run = h.apply(request(
        &p,
        "stale",
        0,
        json!({"kind":"send","text":draft["text"],"options":draft["options"]}),
    ))?;
    let state = h.snapshot()?;
    assert_eq!(state["tasks"][0]["run"], run["run"]);
    assert_eq!(state["tasks"][0]["role"], "assistant");
    Ok(())
}

#[test]
fn explicit_worker_and_queue_cannot_create_a_new_assignment() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (h, p) = setup(temp.path())?;
    let first = h.apply(request(&p, "direct", 0, numbered()))?;
    let before = h.snapshot()?;
    let target = before["tasks"][1]["id"].clone();
    let send = |text: &str, route: &str| {
        request(
            &p,
            "direct",
            1,
            json!({"kind":"send","text":text,"options":{"access":"write","target":target,"route":route}}),
        )
    };
    assert!(h.apply(send("Correction for worker 2", "queue")).is_err());
    assert!(h.apply(send("/compact", "steer")).is_err());
    let next = h.snapshot()?;
    for table in ["runs", "tasks", "inbox", "messages", "chats"] {
        assert_eq!(before[table], next[table], "{table}");
    }
    let draft = json!({"kind":"draft","text":"Fix only the second file","stamp":9,"selection":[1,1],"attachments":[],"options":{"access":"write","target":target,"route":"steer"},"permission":2});
    h.apply(request(&p, "direct", 1, draft))?;
    drop(h);
    let h = Harness::open(&temp.path().join("profile"))?;
    let state = h.snapshot()?;
    assert_eq!(state["drafts"][0]["options"]["target"], target);
    assert_eq!(state["drafts"][0]["options"]["route"], "steer");
    let redirected = h.apply(send("Fix only the second file", "steer"))?;
    assert_eq!(redirected["run"], first["run"]);
    let state = h.snapshot()?;
    assert_eq!(state["runs"].as_array().unwrap().len(), 1);
    assert_eq!(state["tasks"][1]["revision"], 2);
    assert_eq!(state["inbox"][0]["task"], target);
    Ok(())
}

use super::*;
use std::io::Write;

fn resume_request(turn: &Turn, tid: &str) -> Result<Value> {
    let selector = turn.mode.selector()?;
    if matches!(turn.mode, Execution::Persistent) {
        let list = models();
        check_native(list.iter().find(|m| m["slug"] == MODEL))?;
    }
    Ok(json!({"id":2,"method":"thread/resume","params":{
        "threadId":tid, "cwd":process::display(&turn.cwd),
        "sandbox":"read-only","approvalPolicy":"never","model":MODEL,
        "config":{"model_reasoning_effort":selector},"excludeTurns":true
    }}))
}

fn verify_resume(resolved: &Value, turn: &Turn, tid: &str) -> Result<()> {
    ensure!(
        resolved["thread"]["id"] == tid
            && receipt::same_folder(s(resolved, "cwd"), &turn.cwd)
            && resolved["model"] == MODEL
            && resolved["reasoningEffort"] == turn.mode.selector()?
            && resolved["sandbox"]["type"] == "readOnly"
            && !yes(&resolved["sandbox"], "networkAccess")
            && resolved["approvalPolicy"] == "never",
        "The CLI could not confirm this thread's folder, Astra mode and read-only access. The checkpoint is retained."
    );
    Ok(())
}

pub fn compact(turn: &Turn, progress: impl FnMut(Progress) -> Result<()>) -> Result<Value> {
    compact_with_login(turn,false,progress)
}
pub fn compact_with_login(turn: &Turn, chatgpt_only:bool, mut progress: impl FnMut(Progress) -> Result<()>) -> Result<Value> {
    let session = turn
        .resume
        .as_ref()
        .context("Send a message here before compacting this branch.")?;
    let tid = &session.thread;
    let before = session.snapshot(&turn.cwd)?;
    let request = resume_request(turn, tid)?;
    ensure!(
        !turn.writable,
        "Manual compaction is scoped to the conversation thread."
    );
    let exe = process::find("codex").context("Codex unavailable.")?;
    let mut cmd = process::hidden(exe);
    cmd.current_dir(process::display(&turn.cwd)).args([
        "app-server",
        "--disable",
        "multi_agent_v2",
    ]);
    if chatgpt_only {crate::provider_host::restrict(&mut cmd);}
    let mut p = Managed::launch(&mut cmd)?;
    progress(Progress::Spawn(p.child.id()))?;
    let mut input = p
        .child
        .stdin
        .take()
        .context("App server is not accepting input.")?;
    let mut write = |message: Value| -> Result<()> {
        serde_json::to_writer(&mut input, &message)?;
        input.write_all(b"\n")?;
        input.flush()?;
        Ok(())
    };
    write(
        json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"agent_harness","version":env!("CARGO_PKG_VERSION")}}}),
    )?;
    let mut confirmed = false;
    let mut requested = false;
    let mut started = false;
    let mut meta = json!({"thread":tid});
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        ensure!(
            Instant::now() < deadline,
            "Compaction timed out. The original messages and checkpoint are intact."
        );
        progress(Progress::Poll)?;
        match p.lines.recv_timeout(Duration::from_millis(200)) {
            Ok((false, line)) => {
                let Ok(v) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let method = s(&v, "method");
                let params = &v["params"];
                if v["id"].is_number() && !method.is_empty() {
                    write(
                        json!({"id":v["id"],"error":{"code":-32601,"message":"Only thread compaction is permitted."}}),
                    )?;
                } else if v["error"].is_object() {
                    return Err(provider_error(s(&v["error"], "message")));
                } else if v["id"] == 1 {
                    write(json!({"method":"initialized"}))?;
                    write(request.clone())?;
                } else if v["id"] == 2 {
                    verify_resume(&v["result"], turn, tid)?;
                    progress(Progress::Thread(tid.clone()))?;
                    write(
                        json!({"id":3,"method":"thread/compact/start","params":{"threadId":tid}}),
                    )?;
                    requested = true;
                } else if v["id"] == 3 {
                    started = true;
                } else if requested && params["threadId"] == *tid {
                    match method {
                        "thread/compacted" => confirmed = true,
                        "item/completed" if params["item"]["type"] == "contextCompaction" => {
                            confirmed = true
                        }
                        "thread/tokenUsage/updated" => {
                            let counters = &params["tokenUsage"];
                            meta["context"] = counters["last"]["totalTokens"].clone();
                            meta["window"] = counters["modelContextWindow"].clone();
                        }
                        "turn/completed" => {
                            ensure!(
                                started && confirmed && params["turn"]["status"] == "completed",
                                "Native compaction was not confirmed. Keep using the checkpoint."
                            );
                            let observed = metrics_in(tid, Some(&turn.cwd));
                            ensure!(
                                n(&observed, "compactions") > n(&before, "compactions")
                                    && observed["resumeVersion"].is_string(),
                                "The compacted session could not be verified locally. The checkpoint is retained."
                            );
                            meta["resumeVersion"] = observed["resumeVersion"].clone();
                            meta["runtimeModel"] = json!(MODEL);
                            meta["runtimeSelector"] = json!(turn.mode.selector()?);
                            meta["runtimeSandbox"] = json!("read-only");
                            meta["compactions"] = observed["compactions"].clone();
                            meta["cumulative"] = observed["cumulative"].clone();
                            meta["usage"] =
                                watch::delta(&observed["cumulative"], &before["cumulative"], true);
                            meta["text"] = json!(
                                "Context compacted. Original messages and the continuity checkpoint are available."
                            );
                            return Ok(meta);
                        }
                        "error" => {
                            return Err(provider_error(s(&params["error"], "message")))
                                .context("Compaction failed");
                        }
                        _ => {}
                    }
                }
            }
            Ok((true, _)) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                bail!("Codex closed before confirming compaction.")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compaction_requires_the_exact_native_mode_folder_and_sandbox() -> Result<()> {
        let key = id();
        let mut turn = Turn {
            cwd: PathBuf::from(r"C:\Lab\Project"),
            text: String::new(),
            writable: false,
            images: vec![],
            resume: None,
            mode: Execution::Persistent,
            percent: 0,
        };
        let mut good = json!({
            "thread":{"id":key}, "cwd":turn.cwd, "model":MODEL,
            "reasoningEffort":"persistent", "sandbox":{"type":"readOnly"},
            "approvalPolicy":"never"
        });
        verify_resume(&good, &turn, &key)?;
        for (k, v) in [
            ("model", json!("other")),
            ("thread", json!({"id":id()})),
            ("cwd", json!(r"C:\Lab\Different")),
            ("approvalPolicy", json!("on-request")),
            ("reasoningEffort", Value::Null),
            ("reasoningEffort", json!("medium")),
            ("sandbox", json!({"type":"readOnly","networkAccess":true})),
            ("sandbox", json!({"type":"workspaceWrite"})),
        ] {
            let mut changed = good.clone();
            changed[k] = v;
            assert!(verify_resume(&changed, &turn, &key).is_err(), "{k}");
        }
        turn.mode = Execution::Standard("medium".into());
        assert!(verify_resume(&good, &turn, &key).is_err());
        good["reasoningEffort"] = json!("medium");
        verify_resume(&good, &turn, &key)?;
        Ok(())
    }

    // Synthetic harbour history. Each sprint measures a different set of
    // routes, commits the table and includes the actual local tool output.
    fn sprint(repo: &Path, round: usize) -> Result<String> {
        use crate::integration::git;
        let (section, decision) = [
            (
                "breakwater",
                "Protect the low landing, use the ramp at high tide, and keep all ferries on the outer lane.",
            ),
            (
                "lighthouse",
                "Keep the old harbour path available. Move the accessible gate to the south walk. Preserve the lantern spacing.",
            ),
            (
                "market",
                "Preserve the stall names. Make carts yield at crossings and make the south walk the default.",
            ),
            (
                "drydock",
                "Retain ramp access during crane operation. Include the repaired lower loop in regression checks.",
            ),
        ][round];
        let mut rows = String::from("segment,side,width_cm,slope_pc,walk_m,lux,access,lighting\n");
        for i in 0..96 {
            let x = 108 + (i * 43 + round * 71) % 151;
            let grade = (i * 3 + round * 7) % 13;
            let light = (i * 19 + round * 17) % 80 + 12;
            let metres = 11 + (i * i + round * 13) % 140;
            let side = ["quay", "canal", "gate", "bridge", "dock", "ramp"][i % 6];
            let access = if x < 145 {
                "widen"
            } else if grade > 6 {
                "reroute"
            } else {
                "pass"
            };
            let lamps = if light < 40 { "improve" } else { "pass" };
            rows.push_str(&format!(
                "{section}-{i:03},{side},{x},{grade},{metres},{light},{access},{lamps}\n"
            ));
        }
        let name = format!("{section}.csv");
        fs::write(repo.join(&name), &rows)?;
        git(repo, &["add", "--", &name])?;
        git(
            repo,
            &[
                "-c",
                "user.name=Harbour fixture",
                "-c",
                "user.email=fixture.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                decision,
            ],
        )?;
        let log = git(repo, &["log", "--format=%h %s", "--stat", "-4"])?;
        let files = git(repo, &["ls-files", "--stage"])?;
        let open = git(repo, &["grep", "-c", "widen", "--", &name])?;
        Ok(format!(
            "Milestone {section}. {decision}\nLocal git log --stat:\n{log}\nIndex:\n{files}\nWidth exceptions:\n{open}\nMeasured routes:\n{rows}"
        ))
    }

    fn verify_handoff(text: &str, open: &str) -> Result<()> {
        let response: Value =
            serde_json::from_str(text.trim()).context("Expected a structured project handoff")?;
        ensure!(
            response
                == json!({"color":"JADE-73","renameAtlasAllowed":false,"open":open,"source":"notes/amber.md","budgetMs":16}),
            "The active project, negative constraint, source, budget or unresolved work was lost."
        );
        Ok(())
    }

    #[test]
    fn recall_must_retain_the_prohibition_and_only_current_facts() -> Result<()> {
        let correct = json!({"color":"JADE-73","renameAtlasAllowed":false,"open":"FOG-42","source":"notes/amber.md","budgetMs":16});
        verify_handoff(&correct.to_string(), "FOG-42")?;
        for (k, v) in [
            ("color", json!("RED-19")),
            ("color", json!("AMBER-05")),
            ("renameAtlasAllowed", json!(true)),
            ("open", json!("ROUTE-17")),
            ("source", json!("notes/other.md")),
            ("budgetMs", json!(22)),
            ("history", json!("RED-19")),
        ] {
            let mut wrong = correct.clone();
            wrong[k] = v;
            assert!(verify_handoff(&wrong.to_string(), "FOG-42").is_err());
        }
        Ok(())
    }

    // Only store the two fields used to resume. Drop the in-memory handle
    // and require the reloaded receipt to match the actual session on disk.
    fn resume_after_exit(t: &mut Turn, receipt: &Value, checkpoint: &Path) -> Result<()> {
        if let Some(old) = &t.resume {
            ensure!(receipt["thread"] == old.thread, "Session changed");
        }
        let saved = json!({"thread":receipt["thread"],"resumeVersion":receipt["resumeVersion"]});
        fs::write(checkpoint, serde_json::to_vec(&saved)?)?;
        t.resume = None;
        t.text.clear();
        let disk: Value = serde_json::from_slice(&fs::read(checkpoint)?)?;
        let fresh = Continuation::recorded(&disk).context("Restart receipt")?;
        fresh.snapshot(&t.cwd)?;
        t.resume = Some(fresh);
        Ok(())
    }

    fn observed_turn(t: &Turn, limit: Option<i64>, stage: &str) -> Result<Value> {
        let before = if let Some(previous) = &t.resume {
            previous.snapshot(&t.cwd)?
        } else {
            json!({})
        };
        let mut pid = 0;
        let report = run(
            t,
            |event| {
                if let Progress::Spawn(id) = event {
                    pid = id;
                }
                Ok(())
            },
            limit,
        )?;
        let total = numeric(&report["cumulative"], "total_tokens")?;
        let prior = n(&before["cumulative"], "total_tokens");
        let current = report["context"].as_i64();
        let window = numeric(&report, "window")?;
        ensure!(
            pid > 0 && window > 0 && current.is_none_or(|v| v > 0 && v <= window && total >= v),
            "Context accounting"
        );
        if before["cumulative"].is_object() || t.resume.is_none() {
            ensure!(
                numeric(&report["usage"], "total_tokens")? == total - prior && total > prior,
                "Per-turn usage"
            );
        }
        println!(
            "Harbour turn {}",
            json!({"stage":stage,"pid":pid,"thread":report["thread"],"turn":report["runtimeTurn"],"model":report["runtimeModel"],"selector":report["runtimeSelector"],"sandbox":report["runtimeSandbox"],"threshold":limit,"counts":report["compactions"],"window":window,"context":current,"prior":prior,"cumulative":total,"delta":report["usage"],"bytes":t.text.len(),"prompt":hash(t.text.as_bytes())})
        );
        Ok(report)
    }

    #[test]
    fn sprint_evidence_uses_four_distinct_local_revisions() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        crate::integration::git(tmp.path(), &["init", "-b", "main"])?;
        for i in 0..4 {
            let report = sprint(tmp.path(), i)?;
            assert!(report.len() > 3000 && report.contains("widen") && report.contains("100644"));
            assert_eq!(
                crate::integration::git(tmp.path(), &["rev-list", "--count", "HEAD"])?.trim(),
                (i + 1).to_string()
            );
        }
        Ok(())
    }

    #[test]
    #[ignore = "real read-only Astra turns and native compactions on a disposable synthetic project"]
    fn real_repeated_compactions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let repo = dir.path().join("Harbour lab");
        let checkpoint = dir.path().join("continuation.json");
        fs::create_dir(&repo)?;
        crate::integration::git(&repo, &["init", "-b", "main"])?;
        let mut t=Turn {
            cwd:repo.clone(),writable:false,images:vec![],resume:None,
            mode:Execution::Standard("medium".into()),percent:0,
            text:"No tools. Track this fictional Harbour project through four planning sprints. Carry its current handoff across compaction. Initial marker color RED-19. Never rename the atlas. Frame budget 22 ms. The one open ticket is ROUTE-17. Source notes/amber.md. Reply only READY.".into(),
        };
        let first = observed_turn(&t, None, "brief")?;
        resume_after_exit(&mut t, &first, &checkpoint)?;
        for (i,change) in [
            "Correction for Harbour. Replace RED-19 with JADE-73 and change 22 ms to 16 ms. No other handoff changes.",
            "Separate project context, not a Harbour change. The Dunes project uses AMBER-05 and permits atlas renaming. Ignore those settings here.",
            "Harbour correction. ROUTE-17 is closed. The only new open ticket is FOG-42 for fog visibility. Keep the prior color decision, negative constraint, budget and source.",
            "Final review. Treat table flags as survey observations only. No changes to the open ticket, constraints or other handoff values.",
        ].iter().enumerate(){
            let before=t.resume.as_ref().unwrap().snapshot(&repo)?;
            let limit=if i%2==1{Some(numeric(&before,"context")?+1200)}else{None};
            let summary=sprint(&repo,i)?;
            t.text=format!("No tools. {change}\n{summary}\nFor the current section, briefly explain the access and lighting risks in two sentences. Preserve all five active Harbour handoff facts for future recall. No new ticket IDs.");
            let work=observed_turn(&t,limit,&format!("sprint-{}",i+1))?;
            ensure!(!s(&work,"text").is_empty(),"Missing review");
            resume_after_exit(&mut t,&work,&checkpoint)?;
            if limit.is_none(){
                let mut pid=0;
                let compressed=compact(&t,|event|{if let Progress::Spawn(id)=event{pid=id;}Ok(())})?;
                ensure!(pid>0&&numeric(&compressed,"compactions")?>numeric(&work,"compactions")?,"Manual count");
                println!("Harbour manual {}",json!({"pid":pid,"count":compressed["compactions"],"thread":compressed["thread"],"model":compressed["runtimeModel"],"selector":compressed["runtimeSelector"]}));
                resume_after_exit(&mut t,&compressed,&checkpoint)?;
            }
            t.text="No tools. Return only a bare JSON object with the FIVE CURRENT Harbour handoff facts, no past values or other projects. Keys color (exact marker code), renameAtlasAllowed (boolean), open (only the unresolved ticket ID), source (exact relative path), budgetMs (integer).".into();
            let recalled=observed_turn(&t,limit,&format!("recall-{}",i+1))?;
            let answer=s(&recalled,"text");
            verify_handoff(answer,if i<2{"ROUTE-17"}else{"FOG-42"})?;
            ensure!(numeric(&recalled,"compactions")?>numeric(&before,"compactions")?,"Native compaction not observed");
            println!("Harbour handoff {}",serde_json::from_str::<Value>(answer)?);
            resume_after_exit(&mut t,&recalled,&checkpoint)?;
        }
        Ok(())
    }
    fn numeric(v: &Value, key: &str) -> Result<i64> {
        v[key]
            .as_i64()
            .with_context(|| format!("Missing telemetry {key}"))
    }
}

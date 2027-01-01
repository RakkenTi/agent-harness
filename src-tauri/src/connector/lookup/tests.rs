use super::*;

#[test]
fn only_named_read_requests_select_fixed_actions() {
    let names = json!({"name":"Sample adapter","connector":{"name":"Example service"}});
    for (text, kind) in [
        ("Retrieve my outstanding Example tasks", Query::Outstanding),
        ("get all my Example tasks", Query::Tasks),
        ("show my tasks from Example service", Query::Tasks),
        ("Please show the connector task list.", Query::Tasks),
        ("Verify the connector task list.", Query::Tasks),
        ("What tasks do I have in Example?", Query::Tasks),
        (
            "can you list pending tasks from the connector?",
            Query::Outstanding,
        ),
        ("show me designs from the project connector", Query::Designs),
        ("List requests from my connector", Query::Queue),
        ("Read my connector library", Query::Library),
    ] {
        assert_eq!(question::parse(text, &names), Some(kind), "{text}");
    }
    for text in [
        "Show my tasks",
        "Edit a connector task",
        "What can the connector do?",
        "Get my project tasks",
        "Show my tasks from this project",
        "Retrieve tasks from the sprint board",
        "Check the queue implementation",
        "Use a plugin to sync tasks",
    ] {
        assert_eq!(question::parse(text, &names), None, "{text}");
    }
    assert_eq!(
        question::parse("get tasks from another connector", &names),
        Some(Query::Unknown)
    );
    assert_eq!(
        question::parse("Retrieve my outstanding Example tasks", &Value::Null),
        Some(Query::Unknown)
    );
}

#[test]
fn task_view_uses_only_needed_fields_and_checks_scope() -> Result<()> {
    let mut list = json!({"project":"demo","tasks":[
        {"id":1,"title":"Mountain pass","description":"private notes","state":"To do","priority":"High","owner":"private person"},
        {"id":2,"title":"Hidden draft","state":"Done","priority":"Normal"},
        {"id":3,"title":"Review\nthe river","state":"In review","priority":"Normal","feedback":"private body"}
    ]});
    let result = output::format(Query::Outstanding, &list, "demo", "hidden/")?;
    assert!(
        result.contains("2 outstanding tasks") && result.contains("#1") && result.contains("#3")
    );
    assert!(!result.contains("private") && !result.contains("Hidden draft"));
    let legacy = result.replace("\n\n•", "\n•");
    let table = output::reformat(&legacy, false);
    assert!(table.contains("| #1 | To do | High | Mountain pass |\n| #3 | In review |"));
    assert!(
        output::reformat(&legacy, true).contains("\n- #1 · To do · High · Mountain pass\n- #3")
    );
    assert!(output::format(Query::Tasks, &list, "other", "hidden/").is_err());
    list["tasks"][2]["id"] = json!(1);
    assert!(output::format(Query::Tasks, &list, "demo", "hidden/").is_err());
    Ok(())
}

struct Fixture;
impl Source for Fixture {
    fn read(&self, call: Read) -> Result<Value> {
        assert_eq!(call, Read::Tasks);
        Ok(
            json!({"project":"example","tasks":[{"id":7,"title":"Local sample title","state":"To do",
            "priority":"High","description":"unrelated hidden details","feedback":"malformed reply"}]}),
        )
    }
    fn write(&self, _: Write) -> Result<Value> {
        panic!("No connector writes expected")
    }
}
fn profile() -> Result<(tempfile::TempDir, Harness, Value)> {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("Project");
    std::fs::create_dir(&project)?;
    std::fs::write(project.join("article.txt"), "example")?;
    let h = Harness::open(&temp.path().join("Profile"))?;
    let key = h.write(|tx| projects::add(tx, project.to_str().unwrap(), h.profile()))?;
    let mut p = h.set_trust(key.as_str().unwrap(), 1, true)?;
    crate::extensions::fixture(&mut p);
    h.write(|tx| {
        tx.put("projects", &p)?;
        grant::save(tx, &mut p, &"a".repeat(64))
    })?;
    Ok((temp, h, p))
}
fn send(p: &Value, text: &str) -> Result<Request> {
    Ok(serde_json::from_value(
        json!({"id":id(),"project":p["id"],"chat":id(),"branch":id(),"expected":0,
        "action":{"kind":"send","text":text,"options":{"access":"write","mode":"auto","route":"auto","permission":p["permission"]}}}),
    )?)
}

#[test]
fn reply_followup_formats_local_tasks_without_sending_them_to_a_model() -> Result<()> {
    let (_temp, h, p) = profile()?;
    let req = send(&p, "Show my tasks from the connector")?;
    let access = h.write(|tx| authorize(tx, &p, Query::Tasks))?;
    let result = fetch(&req, &access, Query::Tasks, &Fixture);
    h.apply_local(req.clone(), false, Some(&result))?;
    for (expected, text) in [
        (1, "Format your response in a more readable way."),
        (
            2,
            "No not future responses, I just meant the previous response.",
        ),
        (3, "Please reformat your last answer as a table."),
    ] {
        let mut next = send(&p, text)?;
        next.chat = req.chat.clone();
        next.branch = req.branch.clone();
        next.expected = expected;
        let receipt = dispatch(&h, next, false, &|| true)?;
        assert_eq!(receipt["route"], "local");
        h.write(|tx| {
            let messages = tx.scoped("messages", &req.project, Some(&req.chat))?;
            let reply = messages
                .iter()
                .find(|m| m["role"] == "assistant" && n(m, "revision") == expected + 1)
                .context("Missing formatted reply")?;
            assert!(s(reply, "text").contains("| #7 | To do | High | Local sample title |"));
            assert!(!may_reuse(reply, &json!(["local-only", true])));
            assert!(tx.scoped("runs", &req.project, None)?.is_empty());
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn task_only_result_is_local_one_use_and_absent_from_session_quotes() -> Result<()> {
    let (_temp, h, p) = profile()?;
    let req = send(&p, "Show my tasks from the connector")?;
    let access = h.write(|tx| {
        assert!(task_only(tx, &p));
        assert!(
            !yes(&p, "connector")
                && !yes(&p, "syncWriting")
                && !yes(&p, "applyWriting")
                && !yes(&p, "feedback")
        );
        assert!(
            !reader_scope(tx, &p, &json!({"project":p["id"]}))?[1]
                .as_bool()
                .unwrap_or(true)
        );
        for kind in [Query::Designs, Query::Library, Query::Queue] {
            assert!(authorize(tx, &p, kind).is_err());
        }
        authorize(tx, &p, Query::Tasks)
    })?;
    let result = fetch(&req, &access, Query::Tasks, &Fixture);
    assert!(result.text.contains("Local sample title"));
    assert!(!result.text.contains("unrelated hidden details"));
    assert!(result.blocked.is_empty());
    let receipt = h.apply_local(req.clone(), false, Some(&result))?;
    assert_eq!(receipt["route"], "local");
    assert_eq!(dispatch(&h, req.clone(), false, &|| true)?, receipt);
    h.write(|tx| {
        let rows = tx.scoped("messages", &req.project, Some(&req.chat))?;
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert!(
                yes(&row, "pluginStatus") && yes(&row, "local") && yes(&row, "connectorLookup")
            );
            assert!(!may_reuse(&row, &json!(["any", true])));
            assert!(!yes(&row, "blocked"));
        }
        assert!(tx.scoped("runs", &req.project, None)?.is_empty());
        assert!(tx.scoped("connector", &req.project, None)?.is_empty());
        let session = projects::resolve(
            tx,
            &req.project,
            &json!({"type":"session","id":req.chat}),
            "",
        )?;
        assert!(!session.to_string().contains("Local sample title"));
        assert_eq!(session["preview"], "");
        Ok(())
    })?;
    Ok(())
}

#[test]
fn stale_grant_and_missing_access_are_blocked_locally_without_saving_payload() -> Result<()> {
    let (_temp, h, p) = profile()?;
    let req = send(&p, "Get all my connector tasks")?;
    let current = h.write(|tx| authorize(tx, &p, Query::Tasks))?;
    let result = fetch(&req, &current, Query::Tasks, &Fixture);
    let no = task_access(&h, &req.project, n(&p, "permission"), false, &|| true)?;
    assert_eq!(no["enabled"], false);
    let after = h.project(&req.project)?;
    assert!(!yes(&after, "connectorTaskAccess") && !yes(&after, "connector"));
    assert_eq!(
        h.apply_local(req.clone(), false, Some(&result))?["route"],
        "local"
    );
    let blocked = send(&p, "Retrieve my outstanding connector tasks")?;
    assert_eq!(dispatch(&h, blocked, false, &|| true)?["route"], "local");
    h.write(|tx| {
        assert!(!task_only(tx, &after));
        for row in tx
            .scoped("messages", &req.project, None)?
            .iter()
            .filter(|row| row["role"] == "assistant")
        {
            assert!(
                yes(row, "blocked")
                    && row["blockedKind"] == "permission"
                    && !row.to_string().contains("Local sample title")
            );
        }
        assert!(tx.scoped("runs", &req.project, None)?.is_empty());
        Ok(())
    })?;
    Ok(())
}

#[test]
fn task_only_binding_does_not_follow_new_permissions_or_replace_full_connection() -> Result<()> {
    let (_temp, h, p) = profile()?;
    let pid = s(&p, "id");
    let req = send(&p, "Get my connector tasks")?;
    let access = h.write(|tx| authorize(tx, &p, Query::Tasks))?;
    let stale = fetch(&req, &access, Query::Tasks, &Fixture);
    let mut current = h.set_trust(pid, 2, false)?;
    assert_eq!(
        h.apply_local(req.clone(), false, Some(&stale))?["route"],
        "local"
    );
    let answer = h.write(|tx| {
        Ok(tx
            .scoped("messages", pid, Some(&req.chat))?
            .into_iter()
            .find(|row| row["role"] == "assistant"))
    })?;
    let answer = answer.context("Missing blocked response")?;
    assert!(yes(&answer, "blocked") && !s(&answer, "text").contains("Local sample title"));
    assert!(!yes(&current, "connectorTaskAccess"));
    assert!(!h.write(|tx| Ok(task_only(tx, &current)))?);
    current = h.set_trust(pid, 3, true)?;
    crate::extensions::fixture(&mut current);
    current["connector"] = json!(true);
    h.write(|tx| tx.put("projects", &current))?;
    assert!(
        review_task_access(&h, pid, 4, &|_, _| panic!(
            "No approval may replace a full connection"
        ))
        .is_err()
    );
    assert_eq!(h.project(pid)?, current);
    Ok(())
}

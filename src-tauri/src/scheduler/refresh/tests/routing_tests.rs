use super::*;
use crate::{
    providers::{self, Evidence},
    scheduler::routing,
};

#[test]
fn late_provider_limits_keep_the_selected_effort_and_partial_work_never_replays() -> Result<()> {
    for (notice, partial, expected) in [
        ("Usage limit reached", false, "queued"),
        ("Usage limit reached", true, "paused"),
        ("Connection reset", true, "paused"),
    ] {
        let (f, p) = Lab::project()?;
        let lane = "chatgpt-astra-high";
        enable(&f.h, json!(["local-gguf", lane]))?;
        f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"partial","branch":"primary","expected":0,
            "action":{"kind":"send","text":"Explain this note.","options":{"mode":"solo","access":"read"}}}))?)?;
        let j = f.claim("assistant")?;
        let spec = f.h.write(|tx| routing::request(&tx.0, &j))?.unwrap();
        let mut local = Evidence::subscription("local-gguf", now(), true, vec!["text".into()]);
        local.status = providers::Availability::Unavailable;
        let offers = [local, Evidence::subscription(lane, now(), true, vec!["text".into()])];
        let result = f.h.route(&j, &spec, &offers, |selected| {
            assert_eq!(selected.attempt["providerLane"], lane);
            if partial {
                f.h.progress(selected, Progress::Output("Retain this partial answer".into()))?;
            }
            Err(codex::provider_error(notice))
        });
        f.h.finish(&j, result)?;
        f.h.write(|tx| {
            let task = tx.get("tasks",s(&j.task,"id"))?;
            assert_eq!(task["status"],expected, "{notice} · {}",task["reason"]);
            if notice.starts_with("Usage") {
                assert_eq!(task["usageWait"]["lane"],lane);
                assert_eq!(task["usageWait"]["routed"],true);
                assert_eq!(task["usageWait"]["capability"],"text");
            }
            if partial {
                assert!(s(&task,"reason").contains("Automatic retry stopped"));
                assert_eq!(tx.get("attempts",s(&j.attempt,"id"))?["text"], "Retain this partial answer");
            }
            assert!(queue::claim(tx,0)?.is_none());
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn recovered_worker_uses_only_the_verified_route_even_if_an_earlier_lane_returns() -> Result<()> {
    let (f, p) = Lab::project()?;
    let lane = "chatgpt-astra-high";
    enable(&f.h, json!(["local-gguf", lane]))?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"pinned","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Explain this note.","options":{"mode":"solo","access":"read"}}}))?)?;
    let at = now();
    let ready = |id| Evidence::subscription(id, at, true, vec!["text".into()]);
    f.h.write(|tx| {
        use crate::scheduler::allowance;
        let mut task = tx.list("tasks")?.remove(0);
        allowance::native(tx, &mut task, None, at - 100)?;
        task["usageWait"]["routed"] = json!(true);
        task["usageWait"]["lane"] = json!(lane);
        task["usageWait"]["capability"] = json!("text");
        tx.put("tasks", &task)?;
        let summary = json!({"checkedAt":at,"windows":[{"key":"primary","used":3,"reset":at+60000}]});
        assert_eq!(allowance::observe(tx, &[ready(lane)], &summary, at)?, 1);
        Ok(())
    })?;
    let j = f.claim("assistant")?;
    let spec = f.h.write(|tx| routing::request(&tx.0, &j))?.unwrap();
    let result = f.h.route(&j, &spec, &[ready("local-gguf"), ready(lane)], |selected| {
        assert_eq!(selected.attempt["providerLane"], lane);
        Ok(json!({"text":"Answer"}))
    })?;
    f.h.finish(&j, Ok(result))?;
    Ok(())
}

#[test]
fn only_active_local_astra_waits_probe_and_reapproval_requires_new_evidence() -> Result<()> {
    use crate::scheduler::allowance;
    let (f,p) = Lab::project()?;
    let lane = "chatgpt-astra-high";
    enable(&f.h, json!([lane]))?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"refresh","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Explain this note.","options":{"mode":"solo","access":"read"}}}))?)?;
    f.h.write(|tx| {
        let mut task = tx.list("tasks")?.remove(0);
        let mut run = tx.get("runs",s(&task,"run"))?;
        let at = now();
        allowance::native(tx,&mut task,None,at-100)?;
        task["usageWait"]["lane"] = json!("other-service");
        tx.put("tasks",&task)?;
        assert!(!allowance::subscription_due(tx,at)?);
        task["usageWait"]["lane"] = json!(lane);
        tx.put("tasks",&task)?;
        run["hubSession"] = json!("remote");
        tx.put("runs",&run)?;
        assert!(!allowance::subscription_due(tx,at)?);
        run["hubSession"] = Value::Null;
        run["status"] = json!("paused");
        tx.put("runs",&run)?;
        assert!(!allowance::subscription_due(tx,at)?);
        run["status"] = json!("queued");
        tx.put("runs",&run)?;
        assert!(allowance::subscription_due(tx,at)?);
        let check = |stamp| {
            let offer = Evidence::subscription(lane,stamp,true,vec!["text".into()]);
            let summary = json!({"checkedAt":stamp,"windows":[{"key":"primary","used":3,"reset":at+60000}]});
            allowance::observe(tx,&[offer],&summary,at+1)
        };
        assert_eq!(check(at)?,1);
        let mut held = tx.get("tasks",s(&task,"id"))?;
        held["usageWait"]["verifiedUntil"] = Value::Null;
        tx.put("tasks",&held)?;
        assert_eq!(check(at)?,0);
        assert_eq!(check(at+1)?,1);
        Ok(())
    })
}

#[test]
fn archived_or_replaced_chat_cannot_probe_or_resume_a_held_assignment() -> Result<()> {
    use crate::scheduler::allowance;
    let (f,p) = Lab::project()?;
    let lane = "chatgpt-astra-high";
    enable(&f.h, json!([lane]))?;
    for (chat, before_probe) in [("earlier",true),("later",false)] {
        f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":chat,"branch":chat,"expected":0,
            "action":{"kind":"send","text":"Explain this note.","options":{"mode":"solo","access":"read"}}}))?)?;
        f.h.write(|tx| {
            let mut task = tx.scoped("tasks",p.as_str().unwrap(),Some(chat))?.remove(0);
            let at = now();
            allowance::native(tx,&mut task,None,at-100)?;
            task["usageWait"]["lane"] = json!(lane);
            tx.put("tasks",&task)?;
            let mut source = tx.get("chats",chat)?;
            assert!(allowance::subscription_due(tx,at)?);
            if before_probe {
                source["archived"] = json!(true);
                tx.put("chats",&source)?;
                assert!(!allowance::subscription_due(tx,at)?);
            } else {
                source["branch"] = json!("replaced");
                tx.put("chats",&source)?;
                let offer = Evidence::subscription(lane,at,true,vec!["text".into()]);
                let summary = json!({"checkedAt":at,"windows":[{"key":"primary","used":1,"reset":at+60000}]});
                assert_eq!(allowance::observe(tx,&[offer],&summary,at+1)?,0);
            }
            let stopped = tx.get("tasks",s(&task,"id"))?;
            assert_eq!(stopped["status"],"paused");
            assert!(stopped["usageWait"]["verifiedUntil"].is_null());
            assert_eq!(stopped["attempts"],task["attempts"]);
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn fresh_exhaustion_extends_only_the_due_workers_reset_without_dispatch() -> Result<()> {
    let (f, p) = Lab::project()?;
    let lane = "chatgpt-astra-high";
    enable(&f.h, json!([lane]))?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"window","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Explain this note.","options":{"mode":"solo","access":"read"}}}))?)?;
    f.h.write(|tx| {
        use crate::scheduler::allowance;
        let mut task = tx.list("tasks")?.remove(0);
        let at = now();
        allowance::native(tx, &mut task, Some(at - 5), at - 100)?;
        tx.put("tasks", &task)?;
        let reset = at + 60000;
        let summary = json!({"checkedAt":at,"windows":[{"key":"primary","used":100,"reset":reset}]});
        let mut e = Evidence::subscription(lane, at, true, vec!["text".into()]);
        e.status = providers::Availability::Exhausted;
        e.reset_at = Some(reset);
        let get = || tx.get("tasks", s(&task, "id"));
        assert_eq!(allowance::observe(tx, &[e.clone(), e.clone()], &summary, at)?, 0);
        assert_eq!(get()?, task);
        assert_eq!(allowance::observe(tx, &[e], &summary, at)?, 0);
        let held = get()?;
        assert_eq!(held["usageWait"]["resetAt"], reset);
        assert_eq!(held["usageWait"]["lastProbe"], at);
        assert_eq!(held["capacityAt"], reset);
        assert_eq!(held["attempts"], 0);
        assert!(queue::claim(tx, 0)?.is_none());
        Ok(())
    })
}

#[test]
fn account_wait_requires_the_current_worker_override_and_its_own_selector() -> Result<()> {
    let (f,p) = Lab::project()?;
    enable(&f.h, json!(["native"]))?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"override","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Explain the saved rule.","options":{
            "mode":"solo","access":"read","astra":"persistent",
            "provider":{"revision":1,"order":["chatgpt-astra-high"]}}}}))?)?;
    f.h.write(|tx| {
        use crate::scheduler::allowance;
        let mut task = tx.list("tasks")?.remove(0);
        let at = now();
        allowance::native(tx,&mut task,None,at-100)?;
        tx.put("tasks",&task)?;
        let summary = json!({"checkedAt":at,"windows":[{"key":"primary","used":3,"reset":at+60000}]});
        let evidence = |id| Evidence::subscription(id,at,true,vec!["text".into()]);
        assert_eq!(allowance::observe(tx,&[evidence("chatgpt-astra-persistent")],&summary,at)?,0);
        let high = [evidence("chatgpt-astra-high")];
        task["provider"] = json!({"revision":1,"order":[]});
        tx.put("tasks",&task)?;
        assert_eq!(allowance::observe(tx,&high,&summary,at)?,0);
        task["provider"] = json!({"revision":1,"order":["chatgpt-astra-high"]});
        tx.put("tasks",&task)?;
        assert_eq!(allowance::observe(tx,&high,&summary,at)?,1);
        let held = tx.get("tasks",s(&task,"id"))?;
        assert_eq!(held["usageWait"]["verifiedLane"],"chatgpt-astra-high");
        assert_eq!(held["status"],"queued");
        Ok(())
    })
}

#[test]
fn stale_routing_during_a_usage_hold_pauses_once_until_explicit_reapproval() -> Result<()> {
    let (f,p)=Lab::project()?;
    let lane="chatgpt-astra-high";
    enable(&f.h,json!([lane]))?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"usage-hold","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Explain the saved rule.","options":{"mode":"solo","access":"read"}}}))?)?;
    f.h.write(|tx|{
        use crate::scheduler::allowance;
        let mut t=tx.list("tasks")?.remove(0);
        let at=now();
        allowance::native(tx,&mut t,None,at-100)?;
        t["usageWait"]["routed"]=json!(true);
        t["usageWait"]["lane"]=json!(lane);
        t["usageWait"]["capability"]=json!("text");
        tx.put("tasks",&t)?;
        let mut policy=providers::settings(&tx.0,json!({"op":"get"}))?["policy"].clone();
        policy["preferPrimary"]=json!(false);
        providers::settings(&tx.0,json!({"op":"save","expected":1,"policy":policy}))?;
        let summary=json!({"checkedAt":at,"windows":[{"key":"primary","used":3,"reset":at+60000}]});
        let offers=[Evidence::subscription(lane,at,true,vec!["text".into()])];
        let observe=||allowance::observe(tx,&offers,&summary,at);
        assert_eq!(observe()?,0);
        let get=||tx.get("tasks",s(&t,"id"));
        let held=get()?;
        assert_eq!(held["status"],"paused");
        assert_eq!(held["usageWait"]["lane"],lane);
        assert!(s(&held,"reason").contains("Provider settings changed"));
        assert_eq!(observe()?,0);
        assert_eq!(get()?,held);
        let project=tx.get("projects",s(&held,"project"))?;
        let chat=tx.get("chats",s(&held,"chat"))?;
        for (choice,expected) in [("native",0),(lane,1)] {
            let provider=serde_json::from_value(json!({"revision":2,"order":[choice]}))?;
            crate::plan::provider::set(tx,&project,&chat,s(&held,"id"),n(&get()?,"revision"),&provider)?;
            let mut run=tx.get("runs",s(&held,"run"))?;
            crate::plan::control(tx,&project,&mut run,Some(s(&held,"id")),"resume")?;
            assert_eq!(observe()?,expected);
        }
        let ready=get()?;
        assert_eq!(ready["usageWait"]["verifiedLane"],lane);
        assert_eq!(ready["attempts"],0);
        Ok(())
    })
}

#[test]
fn account_exhaustion_admits_only_fresh_approved_offline_fallbacks() -> Result<()> {
    let (f,p)=Lab::project()?;
    let native="chatgpt-astra-high";
    let local="local-gguf";
    enable(&f.h,json!([native,local]))?;
    let receipt=f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fallback","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Compare the two designs.","options":{
        "mode":"swarm","count":3,"access":"read","route":"queue","textResearch":true}}}))?)?;
    let reset=now()+600_000;
    f.h.write(|tx|{
        let run=tx.get("runs",s(&receipt,"run"))?;
        let chat=tx.get("chats","fallback")?;
        let project=tx.get("projects",p.as_str().unwrap())?;
        let tasks=plan::for_run(tx,&run)?;
        let t=tasks.iter().find(|t|t["role"]=="researcher" && t["number"]==3).unwrap();
        let paid=serde_json::from_value(json!({"revision":1,"order":[native,"openai-astra",local]}))?;
        crate::plan::provider::set(tx,&project,&chat,s(t,"id"),n(t,"revision"),&paid)?;
        assert!(!crate::scheduler::allowance::local_candidate(tx,&tasks.iter()
            .find(|t|t["role"]=="researcher" && t["number"]==1).unwrap(),&run,None)?);
        crate::background::limits::observe(tx,&json!({"limits":{"primary":{"used_percent":100,"resets_at":reset}}}))
    })?;
    let first=f.claim("researcher")?;
    let other=f.claim("researcher")?;
    assert_eq!(first.attempt["localHoldReset"],reset);
    assert!(f.h.write(|tx|queue::claim(tx,0))?.is_none());
    let offers=[native,local].map(|id|Evidence::subscription(id,now(),true,vec!["text".into()]));
    let job=routing::request(&*f.h.db()?,&first)?.unwrap();
    let result=f.h.route(&first,&job,&offers,|selected|{
        assert_eq!(selected.attempt["providerLane"],local);
        assert!(s(&selected.attempt,"providerReason").contains("allowance limit"));
        let turn=f.h.turn(selected,None,true)?;
        assert!(turn.resume.is_none() && turn.images.is_empty() && !turn.writable);
        Ok(json!({"text":"Offline answer"}))
    })?;
    f.h.finish(&first,Ok(result))?;
    let job=routing::request(&*f.h.db()?,&other)?.unwrap();
    let result=f.h.route(&other,&job,&offers[..1],|_|panic!("A stale native offer cannot start"));
    assert!(result.is_err());
    f.h.finish(&other,result)?;
    f.h.write(|tx|{
        let held=tx.get("tasks",s(&other.task,"id"))?;
        assert_eq!(held["usageWait"]["resetAt"],reset);
        assert_eq!(held["attempts"],0);
        assert_eq!(tx.get("tasks",s(&first.task,"id"))?["status"],"completed");
        assert!(queue::claim(tx,0)?.is_none());
        Ok(())
    })
}

#[test]
fn native_hold_allows_local_first_and_blocks_a_late_native_start() -> Result<()> {
    let (f, p) = Lab::project()?;
    enable(&f.h, json!(["chatgpt-astra-high"]))?;
    let send = |chat: &str, order: Value| {
        f.h.apply(serde_json::from_value(json!({
        "id":id(),"project":p,"chat":chat,"branch":format!("branch-{chat}"),"expected":0,
        "action":{"kind":"send","text":"Explain this short note.","options":{"mode":"solo","access":"read",
        "provider":{"revision":1,"order":order}}}
    }))?)
    };
    send("first", json!(["chatgpt-astra-high"]))?;
    let first = f.claim("assistant")?;
    send("second", json!(["local-gguf", "chatgpt-astra-high"]))?;
    send("third", json!(["chatgpt-astra-high"]))?;
    f.h.write(|tx| {
        crate::background::limits::observe(
            tx,
            &json!({"limits":{"primary":{"used_percent":100,"resets_at":now()+600_000}}}),
        )
    })?;
    let local = f.claim("assistant")?;
    assert!(yes(&local.attempt, "localDuringHold"));
    assert_eq!(local.run["chat"], "second");
    assert!(f.h.write(|tx| queue::claim(tx, 0))?.is_none());
    let mut routed = first.clone();
    routed.attempt["providerLane"] = json!("chatgpt-astra-high");
    assert!(
        f.h.check_destination(&routed)
            .unwrap_err()
            .to_string()
            .contains("Reported usage limit")
    );
    Ok(())
}

#[test]
fn a_confirmed_reset_between_selection_and_start_keeps_the_original_worker_pinned() -> Result<()> {
    let (f,p)=Lab::project()?;
    let lane="chatgpt-astra-high";
    enable(&f.h,json!([lane,"local-gguf"]))?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"later","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Explain this note.","options":{"mode":"solo","access":"read"}}}))?)?;
    let j=f.claim("assistant")?;
    let spec=f.h.write(|tx| routing::request(&tx.0,&j))?.unwrap();
    let ready=Evidence::subscription(lane,now(),true,vec!["text".into()]);
    let local=Evidence::subscription("local-gguf",now(),true,vec!["text".into()]);
    let mut next=ready.clone();
    next.status=providers::Availability::Exhausted;
    let reset=now()+60000;
    next.reset_at=Some(reset);
    let result=f.h.route(&j,&spec,&[ready,local],|selected|{
        assert_eq!(selected.attempt["providerLane"],lane);
        let db=f.h.db()?;
        let mut stale=next.clone();
        stale.valid_until=now()-1;
        let err=providers::recheck_free(&db,&spec,lane,&[stale],now()).unwrap_err();
        assert!(!err.is::<providers::ConfirmedLimit>());
        providers::recheck_free(&db,&spec,lane,std::slice::from_ref(&next),now())?;
        panic!("Cannot execute exhausted route.")
    });
    f.h.finish(&j,result)?;
    f.h.write(|tx|{
        let task=tx.get("tasks",s(&j.task,"id"))?;
        assert_eq!(task["status"],"queued");
        assert_eq!(task["attempts"],0);
        assert_eq!(task["usageWait"]["lane"],lane);
        assert_eq!(task["usageWait"]["resetAt"],reset);
        let receipt: (i64,String,i64)=tx.0.query_row("SELECT count(*),status,reset FROM provider_attempts WHERE request=?",
            [s(&j.attempt,"id")],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        assert_eq!(receipt,(1,"exhausted".into(),reset));
        Ok(())
    })
}

#[test]
fn subscription_exhaustion_before_dispatch_releases_leases_without_an_attempt_charge() -> Result<()>
{
    let (f, p) = Lab::project()?;
    enable(&f.h, json!(["chatgpt-astra-high"]))?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"suspended","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Explain this short note.","options":{"mode":"solo","access":"read"}}}))?)?;
    let j = f.claim("assistant")?;
    let spec = f.h.write(|tx| routing::request(&tx.0, &j))?.unwrap();
    let mut empty = Evidence::subscription("chatgpt-astra-high", now(), true, vec!["text".into()]);
    empty.reset_at = Some(now() + 60000);
    empty.status = providers::Availability::Exhausted;
    let result = f.h.route(&j, &spec, &[empty], |_| panic!("no invocation"));
    f.h.finish(&j, result)?;
    f.h.write(|tx| {
        let t = tx.get("tasks", s(&j.task, "id"))?;
        assert_eq!(t["usageWait"]["lane"], "chatgpt-astra-high");
        assert_eq!(t["attempts"], 0);
        assert_eq!(t["status"], "queued");
        assert!(queue::claim(tx, 0)?.is_none());
        assert_eq!(
            tx.0.query_row("SELECT count(*) FROM leases", [], |r| r.get::<_, i64>(0))?,
            0
        );
        Ok(())
    })
}
fn enable(h: &Harness, order: Value) -> Result<()> {
    h.write(|tx| {
        let mut policy = providers::settings(&tx.0, json!({"op":"get"}))?["policy"].clone();
        policy["order"] = order;
        policy["enabled"] = json!(true);
        policy["allowPrivate"] = json!(["chatgpt-astra-high", "chatgpt-astra-ultra", "local-gguf", "native"]);
        providers::settings(&tx.0, json!({"op":"save","expected":0,"policy":policy}))?;
        Ok(())
    })
}

fn direct_policy(h: &Harness, limit: i64) -> Result<crate::direct_api::Quote> {
    h.write(|tx| {
        let mut p = providers::settings(&tx.0, json!({"op":"get"}))?["policy"].clone();
        p["enabled"] = json!(true);
        p["order"] = json!(["deepseek-api","chatgpt-astra-high"]);
        p["allowPrivate"] = p["order"].clone();
        p["allowOverage"] = json!(["deepseek-api"]);
        p["directModels"] = json!({"deepseek-api":"deepseek-flash"});
        p["teams"] = json!([{"id":"mixed","name":"Mixed","roles":[],"workers":[
            {"worker":"researcher-2","order":["chatgpt-astra-high"]}
        ]}]);
        p["defaultTeam"] = json!("mixed");
        for field in ["jobMicros", "dayMicros", "monthMicros"] {
            p[field] = json!(limit);
        }
        providers::settings(&tx.0, json!({"op":"save","expected":0,"policy":p}))?;
        Ok(crate::direct_api::Quote {
            model:"deepseek-flash".into(), ceiling_micros:70, max_output_tokens:256,
        })
    })
}

#[test]
fn direct_coding_needs_project_scope_and_rechecks_before_isolated_apply() -> Result<()> {
    let (f,p) = Lab::project()?;
    let q = direct_policy(&f.h,100)?;
    let lane = "deepseek-api";
    let offers = [providers::direct::offer(lane,q.clone(),now())];
    let permission = f.h.write(|tx| {
        let permission = tx.get("projects",p.as_str().unwrap())?["permission"].clone();
        let mut policy = providers::settings(&tx.0,json!({"op":"get"}))?["policy"].clone();
        policy["codeGrants"] = json!([{"project":p,"permission":permission,"lane":lane,"model":q.model,"maxFiles":3}]);
        let mut request = json!({"op":"save","expected":1,"project":p,"policy":policy});
        providers::direct::grant_scope(&tx.0,&request,&offers)?;
        request["policy"]["codeGrants"][0]["project"] = json!("different");
        assert!(providers::direct::grant_scope(&tx.0,&request,&offers).is_err());
        providers::settings(&tx.0,json!({"op":"save","expected":1,"policy":policy}))?;
        Ok(permission)
    })?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"code","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Add the timing rule in rules.txt.","options":{
        "mode":"solo","access":"write","paths":["rules.txt"]}}}))?)?;
    let j = f.claim("implementer")?;
    assert_eq!(j.run["permission"],permission);
    let job = routing::request(&*f.h.db()?,&j)?.unwrap();
    let preview = json!({"op":"preview","project":p,"expected":2,"job":j.run["id"],
        "worker":j.task["worker"],"role":"implementer","slot":1,"capabilities":["tools"],
        "native":{"task":j.task["id"],"revision":j.task["revision"]}});
    let row = crate::provider_host::native::preview(f.h.profile(),&*f.h.db()?,preview,&offers,now())?;
    assert_eq!(row["lane"],lane,"{row}");
    for field in ["worktree","merge","retryCollection","sessionOrigins","connectorSource","attachments"] {
        let mut unsafe_task = j.task.clone();
        unsafe_task[field] = json!({});
        assert!(providers::direct::code_permission(&j.run,&unsafe_task).is_none());
    }
    let mut multiple = j.task.clone();
    multiple["paths"] = json!(["rules.txt","main.rs","notes.txt"]);
    assert!(providers::direct::code_permission(&j.run,&multiple).is_some());
    for invalid in [json!(["rules.txt","RULES.txt"]), json!(["a.txt","b.txt","c.txt","d.txt"])] {
        multiple["paths"] = invalid;
        assert!(providers::direct::code_permission(&j.run,&multiple).is_none());
    }
    let result = f.h.route(&j,&job,&offers,|selected| {
        let mut tree = f.h.worktree(selected)?;
        let edit = routing::direct::edit_scope(selected,&tree)?;
        assert!(edit.prompt.contains("Original") && !edit.prompt.contains(s(&selected.project,"root")));
        let guard = |prompt| f.h.write(|tx| routing::direct::edit_guard(tx,selected,&tree,&q,prompt));
        assert!(guard(None).is_err());
        guard(Some(&edit.prompt))?;
        assert!(guard(Some(&edit.prompt)).is_err());
        guard(None)?;
        drop(edit);
        fs::write(tree.path.join("rules.txt"),"Title\nFixture proposal\n")?;
        let patch = collect(&mut tree)?;
        assert_eq!(patch.touched, ["rules.txt"]);
        Ok(json!({"text":"isolated proposal","patch":patch,"usage":{"input_tokens":100,"output_tokens":20,"total_tokens":120}}))
    })?;
    f.h.finish(&j,Ok(result))?;
    assert_eq!(fs::read_to_string(f.repo.join("rules.txt"))?,"Title\nOriginal\nFooter\n");
    let verify = f.claim("verification")?;
    assert_eq!(verify.run["id"],j.run["id"]);
    Ok(())
}

#[test]
fn retained_direct_edit_requires_an_explicit_verified_native_continuation() -> Result<()> {
    let (f,p) = Lab::project()?;
    let q = direct_policy(&f.h,100)?;
    let lane = "deepseek-api";
    let native = "chatgpt-astra-high";
    f.h.write(|tx| {
        let permission = tx.get("projects",p.as_str().unwrap())?["permission"].clone();
        let mut policy = providers::settings(&tx.0,json!({"op":"get"}))?["policy"].clone();
        policy["codeGrants"] = json!([{"project":p,"permission":permission,"lane":lane,"model":q.model,"maxFiles":3}]);
        providers::settings(&tx.0,json!({"op":"save","expected":1,"policy":policy}))?;
        Ok(())
    })?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"continue","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Update rules.txt.","options":{
        "mode":"solo","access":"write","paths":["rules.txt"]}}}))?)?;
    let first = f.claim("implementer")?;
    let tid = s(&first.task,"id");
    let spec = routing::request(&*f.h.db()?,&first)?.unwrap();
    let offers = [providers::direct::offer(lane,q.clone(),now()),
        Evidence::subscription(native,now(),true,vec!["tools".into()])];
    let result = f.h.route(&first,&spec,&offers,|selected| {
        assert_eq!(selected.attempt["providerLane"],lane);
        let tree = f.h.worktree(selected)?;
        let scope = routing::direct::edit_scope(selected,&tree)?;
        f.h.write(|tx| routing::direct::edit_guard(tx,selected,&tree,&q,Some(&scope.prompt)))?;
        drop(scope);
        fs::write(tree.path.join("rules.txt"),"Partial edit retained\n")?;
        anyhow::bail!("synthetic interruption after accepted proposal")
    });
    assert!(result.is_err());
    f.h.finish(&first,result)?;
    let checkout = std::path::PathBuf::from(s(&f.h.write(|tx| tx.get("tasks",tid))?,"tree"));
    let resume = || f.h.write(|tx| {
        let mut run = tx.get("runs",s(&first.run,"id"))?;
        crate::plan::control(tx,&first.project,&mut run,Some(tid),"resume")
    });
    let select = |order:Value| f.h.write(|tx| {
        let t = tx.get("tasks",tid)?;
        let chat = tx.get("chats","continue")?;
        let route = serde_json::from_value(json!({"revision":2,"order":order}))?;
        crate::plan::provider::set(tx,&first.project,&chat,tid,n(&t,"revision"),&route)
    });
    assert!(resume().is_err());
    assert!(select(json!([lane,native])).is_err());
    assert!(select(json!(["local-gguf"])).is_err());
    assert!(select(json!(["chatgpt-astra-ultra"])).is_err());
    select(json!([native]))?;
    assert!(f.h.write(|tx| queue::claim(tx,0))?.is_none());
    fs::write(checkout.join("rules.txt"),"unexpected change\n")?;
    assert!(resume().is_err());
    fs::write(checkout.join("rules.txt"),"Partial edit retained\n")?;
    select(json!([native]))?;
    resume()?;
    let next = f.claim("implementer")?;
    assert_eq!(next.task["id"],tid);
    assert!(select(json!([native])).is_err());
    let spec = routing::request(&*f.h.db()?,&next)?.unwrap();
    let result = f.h.route(&next,&spec,&offers,|selected| {
        assert_eq!(selected.attempt["providerLane"],native);
        assert_eq!(selected.attempt["providerCheckpoint"]["from"],first.attempt["id"]);
        let mut tree = f.h.worktree(selected)?;
        assert_eq!(tree.path,checkout);
        assert_eq!(fs::read_to_string(tree.path.join("rules.txt"))?,"Partial edit retained\n");
        let patch = collect(&mut tree)?;
        Ok(json!({"text":"Reviewed retained contribution","patch":patch}))
    })?;
    f.h.finish(&next,Ok(result))?;
    assert_eq!(f.claim("verification")?.run["id"],first.run["id"]);
    f.h.write(|tx| {
        assert!(tx.get("tasks",tid)?["apiCheckpoint"].is_null());
        let report = providers::settings(&tx.0,json!({"op":"budget","expected":2}))?;
        assert_eq!(report["unresolvedMicros"],70);
        Ok(())
    })
}

#[test]
fn direct_brief_failure_holds_only_its_worker_and_never_replays_or_sends_project_data() -> Result<()> {
    let (f,p) = Lab::project()?;
    let q = direct_policy(&f.h, 100)?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"brief","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Compare two designs from this brief.","options":{
        "mode":"swarm","access":"read","route":"queue","textResearch":true,"count":2}}}))?)?;
    let a = f.claim("researcher")?;
    let b = f.claim("researcher")?;
    let (a,b) = if a.task["number"] == 1 {(a,b)} else {(b,a)};
    let mut first = routing::request(&*f.h.db()?, &a)?.unwrap();
    let second = routing::request(&*f.h.db()?, &b)?.unwrap();
    let offers = [
        providers::direct::offer("deepseek-api",q.clone(),now()),
        Evidence::subscription("chatgpt-astra-high",now(),true,vec!["text".into()]),
    ];
    let (ready,wait) = std::sync::mpsc::channel();
    let (done,hold) = std::sync::mpsc::channel();
    let h = &f.h;
    let evidence = &offers;
    std::thread::scope(|scope| -> Result<()> {
        let other = &b;
        let peer = scope.spawn(move || {
            h.route(other,&second,evidence,|selected|{
                assert_eq!(selected.attempt["providerLane"],"chatgpt-astra-high");
                ready.send(())?;
                hold.recv_timeout(std::time::Duration::from_secs(10))?;
                Ok(json!({"text":"independent fixture"}))
            })
        });
        wait.recv_timeout(std::time::Duration::from_secs(10))?;
        let err = f.h.route(&a,&first,evidence,|selected|{
            assert_eq!(selected.attempt["providerLane"],"deepseek-api");
            assert_eq!(selected.attempt["model"],"deepseek-flash");
            assert_eq!(selected.attempt["effort"],"non-thinking");
            let prompt = h.write(|tx| routing::direct::brief(tx, selected))?;
            assert!(prompt.contains("Compare two designs") && !prompt.contains(s(&a.project,"root")));
            let authorize = |text:&str| h.write(|tx| routing::direct::authorize(tx,selected,&q,text));
            assert!(authorize("changed").is_err());
            authorize(&prompt)?;
            assert!(authorize(&prompt).is_err());
            Err(crate::direct_api::TransportFailure.into())
        }).unwrap_err();
        assert!(err.is::<routing::Hold>());
        done.send(())?;
        assert_eq!(peer.join().unwrap()?["text"],"independent fixture");
        h.finish(&a,Err(err))?;
        Ok(())
    })?;
    first.id = "peer".into();
    f.h.write(|tx| {
        assert_eq!(tx.get("tasks",s(&a.task,"id"))?["status"],"paused");
        let status: String = tx.0.query_row("SELECT status FROM provider_attempts WHERE request=? AND lane='deepseek-api'",
            [s(&a.attempt,"id")], |r| r.get(0))?;
        assert_eq!(status, "network");
        let report = providers::settings(&tx.0,json!({"op":"budget","expected":1}))?;
        assert_eq!(report["unresolvedMicros"],70);
        assert!(matches!(providers::reserve(&tx.0,&first,evidence,now())?,providers::Decision::Paused(_)));
        Ok(())
    })
}

#[test]
fn direct_interruption_releases_unsent_budget_and_pauses_after_possible_send() -> Result<()> {
    for sent in [false,true] {
        let (f,p) = Lab::project()?;
        let q = direct_policy(&f.h, 100)?;
        f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"brief","branch":"main","expected":0,
            "action":{"kind":"send","text":"Explain this brief.","options":{"mode":"solo","access":"read"}}}))?)?;
        let j = f.claim("assistant")?;
        let job = routing::request(&*f.h.db()?,&j)?.unwrap();
        let evidence = [providers::direct::offer("deepseek-api",q.clone(),now())];
        let result = f.h.route(&j,&job,&evidence,|selected|{
            assert_eq!(selected.attempt["providerLane"],"deepseek-api");
            if sent {
                f.h.write(|tx| routing::direct::authorize(tx,selected,&q,&routing::direct::brief(tx,selected)?))?;
            }
            // Simulate process loss between reservation and settlement.
            f.h.recover()?;
            Err(anyhow::anyhow!("simulated restart"))
        });
        assert!(result.is_err());
        f.h.write(|tx| {
            let task = tx.get("tasks",s(&j.task,"id"))?;
            assert_eq!(task["status"],if sent {"paused"} else {"queued"});
            let report = providers::settings(&tx.0,json!({"op":"budget","expected":1}))?;
            assert_eq!(report["openMicros"],0);
            assert_eq!(report["unresolvedMicros"],if sent {70} else {0});
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn configured_previews_and_dispatch_follow_manual_worker_overrides() -> Result<()> {
    use crate::provider_host::native;
    let (f, p) = Lab::project()?;
    enable(&f.h, json!(["native"]))?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"worker","branch":"main","expected":0,
        "action":{"kind":"send","text":"Compare three designs.","options":{"mode":"swarm","count":3,"access":"read",
        "astra":"standard","effort":"xhigh","workerModes":{"1":"persistent","2":"standard"}}}}))?)?;
    let at = now();
    let (offers, _) = crate::provider_host::subscription(
        &json!({"account":{"type":"chatgpt","planType":"pro"}}),
        &json!({"rateLimits":{"limitId":"codex","planType":"pro","primary":{"usedPercent":12,"resetsAt":at/1000+3600},
            "credits":{"hasCredits":false,"unlimited":false}}}),
        &["xhigh".into()], at);
    for i in 1..=2 {
        let j = f.claim("researcher")?;
        assert_eq!(j.task["number"], i);
        let mode = if i == 1 { "persistent" } else { "standard" };
        let selector = if i == 1 { "persistent" } else { "xhigh" };
        let db = f.h.db()?;
        let spec = routing::request(&db, &j)?.unwrap();
        let mut q = json!({"op":"preview","expected":1,"project":p,"role":"researcher","slot":i,
            "capabilities":["tools"],"native":{"mode":mode,"effort":"xhigh","strategy":"automatic"}});
        let draft = native::preview(f.h.profile(), &db, q.clone(), &offers, at)?;
        q["worker"] = j.task["worker"].clone();
        q["job"] = j.run["id"].clone();
        q["native"] = json!({"task":j.task["id"],"revision":j.task["revision"]});
        let saved = native::preview(f.h.profile(), &db, q, &offers, at)?;
        drop(db);
        for row in [&draft, &saved] {
            assert_eq!(row["nativeSelector"], selector);
            assert_eq!(row["lane"] == "native", i == 2);
        }
        if i == 1 {
            let wrong = Evidence::subscription("native", at, true, vec!["tools".into()]);
            let mut conflicting = offers.clone();
            conflicting.push(wrong);
            let result = f.h.route(&j, &spec, &conflicting, |_| panic!("unsupported selector"));
            assert!(result.unwrap_err().is::<routing::Hold>());
        } else {
            f.h.route(&j, &spec, &offers, |selected| {
                assert_eq!(selected.attempt["providerLane"], "native");
                assert_eq!(f.h.turn(selected, None, true)?.mode.selector()?, selector);
                let mut scoped = native::bind(&offers, selector);
                let db = f.h.db()?;
                let recheck = |rows: &[Evidence]| providers::recheck_free(&db, &spec, "native", rows, now());
                recheck(&scoped)?;
                assert!(recheck(&native::bind(&offers,"medium")).is_err());
                let e = scoped.iter_mut().find(|e| e.lane == "native").unwrap();
                e.capabilities = vec!["text".into()];
                assert!(recheck(&scoped).is_err());
                Ok(json!({"text":"fixture"}))
            })?;
        }
    }
    Ok(())
}

#[test]
fn late_missing_selector_never_replays_progress_or_arms_catalog_wake() -> Result<()> {
    let (f, p) = Lab::project()?;
    let lane = "chatgpt-astra-high";
    enable(&f.h, json!([lane, "local-gguf"]))?;
    let offers = [lane, "local-gguf"]
        .map(|id| Evidence::subscription(id, now(), true, vec!["text".into()]));
    for (field, value) in [
        ("text", json!("A partial answer")),
        ("firstOutput", json!(now())),
        ("researchToolEvent", json!(true)),
        ("tools", json!({"recent":[]})),
        ("runtimeTurn", json!("turn-1")),
        ("usage", json!({"total_tokens":42})),
        ("directSent", json!(now())),
    ] {
        f.h.apply(serde_json::from_value(json!({
            "id":id(),"project":p,"chat":id(),"branch":id(),"expected":0,
            "action":{"kind":"send","text":"Explain this note.","options":{"mode":"solo","access":"read"}}
        }))?)?;
        let j = f.claim("assistant")?;
        let spec = f.h.write(|tx| routing::request(&tx.0, &j))?.unwrap();
        let result = f.h.route(&j, &spec, &offers, |selected| {
            assert_eq!(selected.attempt["providerLane"], lane, "{field}");
            f.h.write(|tx| {
                let mut a = tx.get("attempts", s(&j.attempt, "id"))?;
                a[field] = value.clone();
                tx.put("attempts", &a)
            })?;
            Err(codex::MissingModel("astra").into())
        });
        f.h.finish(&j, result)?;
        f.h.write(|tx| {
            let t = tx.get("tasks", s(&j.task, "id"))?;
            assert_eq!(t["status"], "paused", "{field}");
            assert!(t["nativeMissing"].is_null());
            let key = s(&j.attempt, "id");
            let count: i64 = tx.0.query_row(
                "SELECT count(*) FROM provider_attempts WHERE request=? AND status='failed'",
                [key], |row| row.get(0),
            )?;
            assert_eq!(count, 1);
            assert_eq!(tx.get("attempts", key)?[field], value);
            assert!(queue::claim(tx, 0)?.is_none());
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn configured_fallback_restores_original_persistent_turn_after_explicit_lane() -> Result<()> {
    let (f, p) = Lab::project()?;
    enable(&f.h, json!(["chatgpt-astra-high", "native"]))?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Explain this note.","options":{"mode":"solo","access":"read","astra":"persistent"}}}))?)?;
    let j = f.claim("assistant")?;
    let spec = routing::request(&*f.h.db()?, &j)?.unwrap();
    let offers = ["chatgpt-astra-high", "chatgpt-astra-persistent"]
        .map(|id| Evidence::subscription(id, now(), true, vec!["text".into()]));
    f.h.route(&j, &spec, &offers, |selected| {
        let turn = f.h.turn(selected, None, true)?;
        if selected.attempt["providerLane"] == "chatgpt-astra-high" {
            assert_eq!(turn.mode.selector()?, "high");
            return Err(crate::codex::MissingModel("test").into());
        }
        assert_eq!(selected.attempt["providerLane"], "native");
        assert!(selected.attempt["effort"].is_null());
        assert_eq!(turn.mode.selector()?, "persistent");
        Ok(json!({"text":"fixture"}))
    })?;
    Ok(())
}

#[test]
fn leased_workers_reserve_and_run_concurrently_without_native_invocation() -> Result<()> {
    let (f, _, mut a, mut b) = live::assignments()?;
    enable(&f.h, json!([]))?;
    let offers = ["chatgpt-astra-high", "chatgpt-astra-ultra"]
        .map(|id| Evidence::subscription(id, now(), true, vec!["tools".into()]));
    let (tx, rx) = std::sync::mpsc::channel();
    let (tx2, rx2) = std::sync::mpsc::channel();
    let launch = |j: &mut Job,
                  lane: &str,
                  send: std::sync::mpsc::Sender<()>,
                  recv: std::sync::mpsc::Receiver<()>|
     -> Result<Value> {
        j.task["provider"] = json!({"revision":1,"order":[lane]});
        let spec = f.h.write(|tx| routing::request(&tx.0, j))?.unwrap();
        f.h.route(j, &spec, &offers, |v| {
            assert_eq!(v.attempt["providerLane"], lane);
            assert_eq!(v.attempt["effort"], providers::astra_effort(lane).unwrap());
            send.send(())?;
            recv.recv_timeout(std::time::Duration::from_secs(5))?;
            Ok(json!({"text":"fixture"}))
        })
    };
    std::thread::scope(|scope| -> Result<()> {
        let first = scope.spawn(|| launch(&mut a, "chatgpt-astra-high", tx, rx2));
        launch(&mut b, "chatgpt-astra-ultra", tx2, rx)?;
        first.join().unwrap()?;
        Ok(())
    })?;
    let db = f.h.db()?;
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM provider_attempts WHERE status='success'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        2
    );
    Ok(())
}
#[test]
fn unstarted_missing_provider_switches_at_read_checkpoint_without_replaying_finished_work()
-> Result<()> {
    let (f, p) = Lab::project()?;
    enable(&f.h, json!(["chatgpt-astra-high", "local-gguf"]))?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Explain this short note.","options":{"mode":"solo","access":"read"}}}))?)?;
    let j = f.claim("assistant")?;
    let spec = f.h.write(|tx| routing::request(&tx.0, &j))?.unwrap();
    let offers = ["chatgpt-astra-high", "local-gguf"]
        .map(|id| Evidence::subscription(id, now(), true, vec!["text".into()]));
    let calls = std::cell::Cell::new(0);
    let result = f.h.route(&j, &spec, &offers, |v| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            assert_eq!(v.attempt["providerLane"], "chatgpt-astra-high");
            return Err(crate::codex::MissingModel("astra").into());
        }
        assert_eq!(v.attempt["providerLane"], "local-gguf");
        assert!(s(&v.attempt, "providerReason").contains("unavailable"));
        Ok(json!({"text":"local fixture"}))
    })?;
    assert_eq!(result["text"], "local fixture");
    assert_eq!(calls.get(), 2);
    assert!(
        f.h.route(&j, &spec, &offers, |_| panic!("must not repeat"))
            .is_err()
    );
    Ok(())
}

#[test]
fn inherited_local_policy_cannot_be_disabled_to_redirect_queued_work() -> Result<()> {
    let (f, p) = Lab::project()?;
    enable(&f.h, json!(["local-gguf"]))?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Explain this short note.","options":{"mode":"solo","access":"read"}}}))?)?;
    let j = f.claim("assistant")?;
    assert_eq!(j.run["providerRevision"], 1);
    let mut prepared = j.clone();
    prepared.attempt["providerLane"] = json!("local-gguf");
    f.h.write(|tx| {
        assert!(routing::request(&tx.0, &j)?.is_some());
        let mut policy = providers::settings(&tx.0, json!({"op":"get"}))?["policy"].clone();
        policy["enabled"] = json!(false);
        providers::settings(&tx.0, json!({"op":"save","expected":1,"policy":policy}))?;
        assert!(routing::request(&tx.0, &j).is_err());
        Ok(())
    })?;
    for candidate in [&j, &prepared] {
        let error = f.h.check_destination(candidate).unwrap_err();
        assert!(error.is::<routing::Hold>() && error.to_string().contains("Inherited provider"));
    }
    let row = f.h.write(|tx| tx.get("attempts", s(&j.attempt, "id")))?;
    assert!(row["promptBytes"].is_null() && row["thread"].is_null() && row["pid"].is_null());
    Ok(())
}

#[test]
fn stopped_research_continues_only_from_approved_visible_output_on_the_offline_lane() -> Result<()> {
    let (f,p) = Lab::project()?;
    let native = "chatgpt-astra-high";
    let local = "local-gguf";
    enable(&f.h,json!([native]))?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"offline","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Compare two designs using this brief.","options":{
            "mode":"swarm","count":2,"access":"read","textResearch":true,"route":"queue"}}}))?)?;
    let a=f.claim("researcher")?;
    let b=f.claim("researcher")?;
    let offers=[native,local].map(|id|Evidence::subscription(id,now(),true,vec!["text".into()]));
    let job=routing::request(&*f.h.db()?,&a)?.unwrap();
    let partial="Design A has lower latency. Compare maintenance next.";
    let outcome=f.h.route(&a,&job,&offers,|selected|{
        f.h.progress(selected,Progress::Output(partial.into()))?;
        anyhow::bail!("synthetic stop")
    });
    f.h.finish(&a,outcome)?;
    f.h.finish(&b,Ok(json!({"text":"OTHER WORKER CONTENT"})))?;
    let choose=|source:&Value,order:Value| f.h.apply(serde_json::from_value(json!({
        "id":id(),"project":p,"chat":"offline","branch":"primary","expected":1,
        "action":{"kind":"setProvider","task":a.task["id"],"revision":1,
            "provider":{"revision":1,"order":order},"checkpoint":source}}))?);
    let origin=&a.attempt["id"];
    assert!(choose(&b.attempt["id"],json!([local])).is_err());
    assert!(choose(origin,json!([local,native])).is_err());
    assert!(choose(origin,json!(["deepseek-api"])).is_err());
    choose(origin,json!([local]))?;
    let task_id=s(&a.task,"id");
    let resume=|| f.h.write(|tx|{
        let mut run=tx.get("runs",s(&a.run,"id"))?;
        crate::plan::control(tx,&a.project,&mut run,Some(task_id),"retry")
    });
    let change=|field:&str,value:Value|f.h.write(|tx|{
        let mut previous=tx.get("attempts",origin.as_str().unwrap())?;
        previous[field]=value;
        tx.put("attempts",&previous)
    });
    assert!(f.h.write(|tx|queue::claim(tx,0))?.is_none());
    change("text",json!("Another result"))?;
    assert!(resume().is_err());
    change("text",json!(partial))?;
    change("connectorSource",json!("unapproved"))?;
    assert!(resume().is_err());
    change("connectorSource",Value::Null)?;
    resume()?;
    let pending=f.claim("researcher")?;
    let pending_job=routing::request(&*f.h.db()?,&pending)?.unwrap();
    let result=f.h.route(&pending,&pending_job,&offers[..1],|_|panic!("unavailable local cannot start"));
    assert!(result.is_err());
    f.h.finish(&pending,result)?;
    f.h.write(|tx|{
        let task=tx.get("tasks",task_id)?;
        assert_eq!(task["status"],"paused");
        assert_eq!(task["attempts"],1);
        assert_eq!(task["researchReceipt"]["from"],*origin);
        let mut run=tx.get("runs",s(&a.run,"id"))?;
        crate::plan::control(tx,&a.project,&mut run,Some(task_id),"resume")?;
        crate::background::limits::observe(tx,&json!({"limits":{"primary":{"used_percent":100,"resets_at":now()+600_000}}}))
    })?;
    let next=f.claim("researcher")?;
    assert_eq!(next.task["worker"],a.task["worker"]);
    assert_eq!(next.attempt["localDuringHold"],true);
    let job=routing::request(&*f.h.db()?,&next)?.unwrap();
    assert_eq!(job.capabilities,["text"]);
    let answer=f.h.route(&next,&job,&offers,|selected|{
        assert_eq!(selected.attempt["providerLane"],local);
        assert_eq!(selected.attempt["providerCheckpoint"]["from"],*origin);
        let t=f.h.turn(selected,None,true)?;
        assert!(!t.writable && t.images.is_empty() && t.resume.is_none());
        assert!(t.text.contains(partial) && t.text.contains("Compare two designs"));
        assert!(!t.text.contains("OTHER WORKER CONTENT") && !t.text.contains(s(&a.project,"root")));
        assert!(t.text.len()<=6144);
        Ok(json!({"text":"Offline continuation"}))
    })?;
    f.h.finish(&next,Ok(answer))?;
    f.h.write(|tx|{
        assert_eq!(tx.get("tasks",s(&b.task,"id"))?["attempts"],1);
        assert_eq!(tx.get("tasks",task_id)?["status"],"completed");
        Ok(())
    })
}

#[test]
fn approved_brief_swarm_isolates_local_text_and_switches_one_worker_only() -> Result<()> {
    let (f, p) = Lab::project()?;
    enable(&f.h, json!(["chatgpt-astra-high"]))?;
    let send = |access: &str, brief: &str| {
        f.h.apply(serde_json::from_value(json!({
            "id":id(),"project":p,"chat":"brief","branch":"primary","expected":0,
            "action":{"kind":"send","text":brief,"options":{"mode":"swarm","count":2,
              "access":access,"textResearch":true,"route":"queue"}}
        }))?)
    };
    assert!(send("write", "Write the report").is_err());
    assert!(send("read", &"A".repeat(4501)).is_err());
    let receipt = send("read", "Compare the two designs from this brief.")?;
    let tasks =
        f.h.write(|tx| plan::for_run(tx, &tx.get("runs", s(&receipt, "run"))?))?;
    for task in tasks.iter().filter(|v| v["role"] == "researcher") {
        let order = if task["number"] == 1 {
            json!(["chatgpt-astra-high", "local-gguf"])
        } else {
            json!(["chatgpt-astra-ultra"])
        };
        let select = |revision: i64| {
            f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"brief","branch":"primary","expected":1,
            "action":{"kind":"setProvider","task":task["id"],"revision":revision,"provider":{"revision":1,"order":order}}}))?)
        };
        select(1)?;
        assert!(select(1).is_err());
    }
    let (a, b) = (f.claim("researcher")?, f.claim("researcher")?);
    let (a, b) = if a.task["number"] == 1 {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(a.task["revision"], 2);
    assert_eq!(a.task["briefRevision"], 2);
    let offers = ["chatgpt-astra-high", "chatgpt-astra-ultra", "local-gguf"]
        .map(|id| Evidence::subscription(id, now(), true, vec!["text".into()]));

    let prep = |j: &Job| {
        f.h.write(|tx| routing::request(&tx.0, j)?.context("Missing route"))
    };
    let mut revised = a.clone();
    revised.task["revision"] = json!(3);
    assert_eq!(prep(&revised)?.capabilities, vec!["tools"]);
    let mut ordinary = a.clone();
    ordinary.run["options"]["textResearch"] = json!(false);
    assert_eq!(prep(&ordinary)?.capabilities, vec!["tools"]);
    let first = prep(&a)?;
    let second = prep(&b)?;
    assert_eq!(first.capabilities, vec!["text"]);
    let (ready, wait) = std::sync::mpsc::channel();
    let (done, hold) = std::sync::mpsc::channel();
    std::thread::scope(|scope| -> Result<()> {
        let h = &f.h;
        let other = &b;
        let evidence = &offers;
        let peer = scope.spawn(move || {
            h.route(other, &second, evidence, |v| {
                assert_eq!(v.attempt["effort"], "ultra");
                ready.send(())?;
                hold.recv_timeout(std::time::Duration::from_secs(6))?;
                Ok(json!({"text":"independent result"}))
            })
        });
        wait.recv_timeout(std::time::Duration::from_secs(6))?;
        let out = f.h.route(&a, &first, &offers, |selected| {
            if selected.attempt["providerLane"] == "chatgpt-astra-high" {
                return Err(crate::codex::MissingModel("test").into());
            }
            assert_eq!(selected.attempt["providerLane"], "local-gguf");
            let t = f.h.turn(selected, None, true)?;
            assert!(
                t.text.contains("Compare the two designs")
                    && t.text.contains(s(&selected.task, "specialty"))
            );
            assert!(t.images.is_empty() && !t.writable && t.resume.is_none());
            assert!(!t.text.contains(s(&selected.project, "root")));
            Ok(json!({"text":"local result"}))
        })?;
        done.send(())?;
        f.h.finish(&a, Ok(out))?;
        f.h.finish(&b, peer.join().unwrap())?;
        Ok(())
    })?;
    let leader = f.claim("lead")?;
    assert_eq!(prep(&leader)?.capabilities, vec!["tools"]);
    assert!(
        f.h.route(&a, &first, &offers, |_| panic!("completed"))
            .is_err()
    );
    Ok(())
}

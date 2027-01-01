use crate::{
    Harness,
    codex::{self, Progress, Turn},
    plan, secrets,
    store::*,
};
use anyhow::{Context, Result, ensure};
use rusqlite::params;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::atomic::Ordering, thread};
mod budget;
mod blocked;
mod capacity;
pub(crate) use capacity::Headroom;
pub(crate) mod allowance;
mod completion;
pub(crate) use completion::Pending;
mod queue;
mod routing;
pub(crate) use queue::aggregate;
#[cfg(test)]
pub(crate) fn test_admission(tx: &Tx) -> Result<bool> {
    Ok(queue::claim(tx, 0)?.is_some())
}
mod acceptance;
#[cfg(test)]
mod dependency_tests;
mod learning;
mod supervised;
pub(crate) use supervised::bind_hub;
pub(crate) use supervised::edit::validate_hub_edit;
mod recovery;
mod references;
mod refresh;
mod worker;

const PARTIAL_HOLD: &str = "Automatic retry stopped. Inspect the previous worker output or tool activity before continuing.";

fn has_partial_work(attempt: &Value) -> bool {
    attempt["firstOutput"].is_i64() || !s(attempt, "text").trim().is_empty()
        || attempt["tools"].is_object() || yes(attempt,"researchToolEvent")
}

// An adapter's preflight error can arrive after progress has been persisted.
// The durable attempt takes precedence over the error classification.
fn before_model_start(attempt: &Value) -> bool {
    !has_partial_work(attempt)
        && ["thread", "pid", "usage", "runtimeTurn", "directSent"]
            .iter()
            .all(|key| attempt[*key].is_null())
}

#[derive(Clone)]
struct Job {
    project: Value,
    task: Value,
    run: Value,
    attempt: Value,
    settings: Value,
}
impl Job {
    fn restricted_login(&self) -> bool {
        self.attempt["providerLane"].is_string() || self.attempt["usageRecovery"].is_object()
    }
    fn check(&self, tx: &Tx) -> Result<Value> {
        supervised::check(tx, self)?;
        let task = tx.get("tasks", s(&self.task, "id"))?;
        ensure!(
            task["attempt"] == self.attempt["id"]
                && task["revision"] == self.task["revision"]
                && task["status"] == "working",
            "Worker stopped or redirected."
        );
        let p = tx.get("projects", s(&self.project, "id"))?;
        if !yes(&task, "committing")
            && (self.run["pluginPin"]["packages"].is_object()
                || p["plugins"] != self.project["plugins"]
                || p["extensionMatch"] != self.project["extensionMatch"])
        {
            crate::plugins::recheck(tx, &p, &self.run)?;
        }
        ensure!(
            p["permission"] == self.project["permission"],
            "Permission changed."
        );
        if self.run["side"].is_object() {
            crate::side::recheck(tx, &self.run, &p)?;
        }
        plan::require_worker(tx, &p, &self.run, &task)?;
        plan::dependency::require(tx, &self.run)?;
        if crate::background::limits::proactive(&self.run) && !yes(&task, "committing") {
            crate::background::goals::valid(tx, &p, &self.run)?;
        }
        ensure!(
            ["connector", "connectorRevision", "connectorIdentity", "connectorGrant"]
                .iter()
                .all(|key| p[*key] == self.project[*key]),
            "Connector permissions changed. Recheck the linked context."
        );
        ensure!(
            tx.0.query_row(
                "SELECT count(*) FROM leases WHERE owner=? AND token=?",
                params![s(&task, "id"), s(&self.attempt, "id")],
                |r| r.get::<_, i64>(0)
            )? > 0,
            "Lease expired."
        );
        Ok(task)
    }
}
impl Harness {
    pub(crate) fn recover(&self) -> Result<()> {
        // Read only meter receipts from in-flight attempts whose permission
        // revision still matches. Never scan transcripts inside a write txn.
        let interrupted = self.write(|tx| {
            let mut query = tx.0.prepare_cached(
                "SELECT body FROM records WHERE collection='attempts'
                 AND json_extract(body,'$.status')='working'
                 AND json_type(body,'$.usageBoundary')='object'",
            )?;
            let mut rows = Vec::new();
            for attempt in query.query_map([], |r| r.get::<_, Value>(0))? {
                let attempt = attempt?;
                if let Some(project) = tx.find("projects", s(&attempt, "project"))?
                    && attempt["usagePermission"] == project["permission"]
                    && attempt["usagePermission"].is_number()
                    && tx
                        .find("tasks", s(&attempt, "task"))?
                        .is_some_and(|t| t["attempt"] == attempt["id"])
                {
                    rows.push(attempt);
                }
            }
            Ok(rows)
        })?;
        let receipts = interrupted
            .into_iter()
            .map(|a| (s(&a, "id").to_owned(), codex::usage::late(&a)))
            .collect::<std::collections::HashMap<_, _>>();
        self.write(|tx|{
            crate::delivery::interrupt(tx)?;
            crate::publication::interrupt(tx)?;
            for mut row in tx.list("approvals")?.into_iter().filter(|r|r["operation"]=="vc14"&&r["status"]=="running"){
                row["status"]=json!("inspect");
                tx.put("approvals",&row)?;
                tx.audit(&row,"Machine operation","The previous session ended before confirmation. Check installed apps before retrying.")?;
            }
            let mut settings=tx.get("settings","global")?;
            if !yes(&settings,"resumeProactive")&&tx.list("projects")?.iter().any(|p|yes(p,"proactive")){
                settings["pauseProactive"]=json!(true);
                tx.put("settings",&settings)?;
            }
            for mut row in tx.list("captures")?.into_iter().filter(|r|matches!(s(r,"status"),"running"|"stopping")){
                row["status"]=json!("interrupted");row["reason"]=json!("Interrupted before media checks finished. Run the capture again.");
                tx.put("captures",&row)?;
            }
            for mut task in tx.list("tasks")? {
                let status=s(&task,"status");
                let missing=status=="blocked"&&matches!(s(&task,"nativeMissing"),"astra"|"persistent"|"ultra");
                if !missing&&!matches!(status,"working"|"verifying"|"redirecting"|"pausing"|"stopping"|"interrupted"|"queued"){continue;}
                let mut r=tx.get("runs",s(&task,"run"))?;
                let auto=crate::background::limits::proactive(&r);
                let resume=yes(&settings,if auto{"resumeProactive"}else{"resumeAssigned"});
                // Only explicit model holds participate in automatic recovery. A
                // review or permission block must survive a restart unchanged.
                if status=="queued"||missing{
                    if resume{
                        if task["usageWait"].is_object(){
                            task["usageWait"]["verifiedUntil"]=Value::Null;
                            tx.put("tasks",&task)?;
                        }
                        continue;
                    }
                    task["nativeMissing"]=Value::Null;
                    task["status"]=json!(if auto{"paused"}else{"interrupted"});
                    task["trayPaused"]=json!(auto);task["reason"]=json!("Automatic resumption is off. Resume when ready.");
                    tx.put("tasks",&task)?;queue::aggregate(tx,&mut r)?;
                    continue;
                }
                let mut sent_direct = false;
                let mut partial = false;
                if let Some(mut a)=tx.find("attempts",s(&task,"attempt"))? {
                    sent_direct = crate::providers::direct::interrupt(&tx.0, &a, now())?;
                    partial = has_partial_work(&a);
                    if a["status"]=="working" {
                    if let Some(reading)=receipts.get(s(&a,"id")) {
                        codex::usage::recover(&mut a,reading);
                        crate::background::limits::observe(tx,&a)?;
                    }
                    a["status"]=json!("interrupted");a["ended"]=json!(now());tx.put("attempts",&a)?;
                    }
                }
                let stage=match status{
                    "stopping"=>"cancelled","pausing"=>"paused",
                    _ if sent_direct=>"paused",
                    _ if yes(&task,"committing")=>"blocked",
                    _ if partial=>"paused",
                    _ if resume && (n(&task,"attempts")<3||n(&task,"quotaWaits")>0)=>"queued",
                    _ if auto&&!resume=>"paused",
                    _=>"interrupted"
                };
                let manual_pause = status == "pausing";
                task["trayPaused"]=json!(auto&&!resume&&!partial&&!sent_direct&&stage=="paused"&&!manual_pause);
                task["status"]=json!(stage);
                task["reason"]=json!(if yes(&task,"committing"){"Reconcile the pending integration receipt before retrying."}else{"Recovered after supervisor restart. Previous attempt retained."});
                if sent_direct && stage=="paused" {
                    task["reason"]=json!("A direct API request may have been sent. Check provider billing and the retained reservation before resuming.");
                } else if partial && stage=="paused" && !manual_pause {
                    task["reason"]=json!(PARTIAL_HOLD);
                }
                tx.put("tasks",&task)?;queue::aggregate(tx,&mut r)?;
                tx.audit(&task,"Recovery",s(&task,"reason"))?;
            }
            tx.0.execute("DELETE FROM leases",[])?;
            Ok(())
        })
    }
    pub fn tick(&self) -> Result<()> {
        let mut handles = self
            .0
            .threads
            .lock()
            .map_err(|_| anyhow::anyhow!("Worker registry unavailable"))?;
        if self.0.stopping.load(Ordering::Acquire) {
            return Ok(());
        }
        let mut i = 0;
        while i < handles.len() {
            if handles[i].is_finished() {
                if handles.swap_remove(i).join().is_err() {
                    anyhow::bail!("A worker crashed. Restart to reconcile its checkpoint.");
                }
            } else {
                i += 1;
            }
        }
        // Keep unrelated work running during recovery. If writes are also
        // unavailable, the UI still needs the actionable recovery notice.
        let recovery = self.retry_completions(false);
        if self
            .0
            .completions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
            >= 32
        {
            return recovery;
        }
        recovery.and(self.dispatch_workers(&mut handles))
    }
    fn dispatch_workers(&self, handles: &mut Vec<thread::JoinHandle<()>>) -> Result<()> {
        supervised::edit::reap(self, false)?;
        if crate::update::check_id().is_some() {
            return Ok(());
        }
        self.write(|tx| crate::background::goals::dispatch(tx, now()))?;
        while let Some(job) = self.write(|tx| queue::claim_scheduled(tx, handles.len(), &self.headroom()))? {
            let h = self.clone();
            handles.push(thread::spawn(move || {
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| h.perform_supervised(&job)))
                        .unwrap_or_else(|_| {
                            Err(anyhow::anyhow!(
                                "Worker crashed. The worktree was retained."
                            ))
                        });
                let _ = h.finish(&job, result);
            }));
        }
        Ok(())
    }
    fn progress(&self, j: &Job, event: Progress) -> Result<()> {
        ensure!(
            !self.0.stopping.load(Ordering::Acquire),
            "Stopping at a checkpoint."
        );
        self.write(|tx|{
            j.check(tx)?;
            if matches!(event,Progress::Poll){return Ok(());}
            let mut a=tx.get("attempts",s(&j.attempt,"id"))?;
            let sample = match &event {
                Progress::Metrics(_) => timeline::Sample::Command,
                Progress::Load(_) => timeline::Sample::Load,
                Progress::Output(_) => timeline::Sample::Output,
                Progress::Usage(v) if v["total_tokens"].is_i64() => timeline::Sample::Usage,
                _ => timeline::Sample::Internal,
            };
            match event{
                Progress::Spawn(pid)=>a["pid"]=json!(pid),
                Progress::UsageBoundary(boundary)=>{
                    ensure!(a["thread"]==boundary["thread"]&&a["usageBoundary"].is_null(),"Unexpected usage boundary.");
                    a["usagePermission"]=j.project["permission"].clone();
                    a["usageBoundary"]=boundary;
                }
                Progress::Thread(tid)=>{
                    ensure!(!tx.list("attempts")?.iter().any(|x|x["thread"]==tid&&x["scope"]!=a["scope"]),"Thread does not match permission scope");
                    a["thread"]=json!(tid);
                    for mut note in tx.scoped("inbox",s(&j.project,"id"),Some(s(&j.run,"chat")))?{
                        if note["task"]==j.task["id"]&&note["status"]=="pending"&&n(&note,"revision")<=n(&j.task,"revision"){
                            note["status"]=json!("applied");note["acknowledged"]=a["id"].clone();note["appliedThread"]=a["thread"].clone();note["appliedAt"]=json!(now());tx.put("inbox",&note)?;
                        }
                    }
                }
                Progress::Metrics(metrics)=>a["tools"]=metrics,
                Progress::Load(load)=>a["workload"]=load,
                Progress::Output(text)=>{
                    if plan::role(&j.task)=="researcher" && yes(&j.run["options"],"textResearch") {
                        a["researchOutput"]=json!(true);
                    }
                    if a["firstOutput"].is_null(){a["firstOutput"]=json!(now());}
                    if matches!(plan::role(&j.task),"implementer"|"researcher"){
                        for line in text.lines().filter_map(|l|l.trim().strip_prefix("@worker ")).take(3){
                            let Some((number,msg))=line.split_once(':')else{continue};
                            let Ok(number)=number.parse::<i64>()else{continue};
                            let Some(peer)=plan::for_run(tx,&j.run)?.into_iter().find(|t|n(t,"number")==number&&t["role"]==j.task["role"]&&t["id"]!=j.task["id"])else{continue};
                            let body=msg.trim().chars().take(1000).collect::<String>();
                            let key=hash(format!("{}:{}:{body}",j.task["id"],peer["id"]));
                            if tx.find("inbox",&key)?.is_some(){continue;}
                            if body.is_empty(){continue;}
                            let mut revision=peer["revision"].clone();
                            let mut status=if matches!(s(&peer,"status"),"queued"|"paused"|"redirecting"){"pending"}else{"recorded"};
                            let redirected=tx.scoped("inbox",s(&j.project,"id"),Some(s(&j.run,"chat")))?.into_iter().filter(|v|v["task"]==peer["id"]&&v["from"]!="user"&&v["status"]!="recorded").count();
                            // A model note alone must never kill and relaunch
                            // an expensive render or a local recovery. Keep it
                            // in the inbox for the next explicit checkpoint.
                            if peer["status"]=="working"&&redirected<2&&!budget::render(&peer)&&!budget::local_collection(&peer){
                                let mut current=tx.get("runs",s(&j.run,"id"))?;
                                current["revision"]=json!(n(&current,"revision")+1);
                                let targets=std::collections::HashSet::from([s(&peer,"id").to_owned()]);
                                plan::invalidate(tx,&current,&targets,"Applying a peer handoff from a retained checkpoint")?;
                                current["technical"]=json!("pending");current["status"]=json!("redirecting");
                                tx.put("runs",&current)?;
                                plan::checkpoint(tx,&current)?;
                                revision=tx.get("tasks",s(&peer,"id"))?["revision"].clone();
                                status="pending";
                            }
                            let receiving=tx.find("attempts",s(&peer,"attempt"))?.unwrap_or_default();
                            tx.put("inbox",&json!({"id":key,"senderAttempt":a["id"],"connectorSource":a["connectorSource"],"fromThread":a["thread"],"receivingAttempt":receiving["id"],"receivingThread":receiving["thread"],"project":j.project["id"],"chat":j.run["chat"],"task":peer["id"],"run":j.run["id"],"from":j.task["worker"],"text":body,"revision":revision,"status":status,"at":now()}))?;
                            tx.audit(&a,&format!("Handoff to worker {number}"),&body)?;
                        }
                    }
                    a["text"]=json!(text)
                },
                Progress::Activity(label,body)=>{
                    if plan::role(&j.task)=="researcher" && yes(&j.run["options"],"textResearch")
                        && label.contains(" · ") {
                        a["researchToolEvent"]=json!(true);
                    }
                    tx.audit(&a,&label,&body)?
                },
                Progress::Usage(mut usage)=>{
                    if let Some(obj)=usage.as_object_mut(){
                        if let Some(limits)=obj.remove("limits").filter(Value::is_object){
                            a["limits"]=limits;
                            crate::background::limits::observe(tx,&a)?;
                        }
                        for key in ["context","window","compactions"]{
                            if let Some(value)=obj.remove(key){a[key]=value;}
                        }
                        a["sampledAt"]=json!(now());
                    }
                    codex::usage::record(&mut a,&usage,usage["usageStatus"]=="reset");
                    a["updated"]=json!(now());
                    tx.put_attempt(&a,sample)?;
                    return Ok(());
                }
                Progress::Poll=>{}
            }
            a["updated"]=json!(now());tx.put_attempt(&a,sample)
        })
    }
    fn persist_completion(&self, j: &Job, result: &completion::Outcome) -> Result<()> {
        let failure = if result.is_err() {
            let attempt = self.write(|tx| {
                let row = tx.get("attempts", s(&j.attempt, "id"))?;
                let p = tx.get("projects", s(&j.project, "id"))?;
                Ok(
                    (row["status"] == "working" && row["usagePermission"] == p["permission"])
                        .then_some(row),
                )
            })?;
            attempt.as_ref().map(codex::usage::late).unwrap_or_default()
        } else {
            Value::Null
        };
        self.write(|tx|{
            let token=s(&j.attempt,"id");
            let mut task=tx.get("tasks",s(&j.task,"id"))?;
            let mut run=tx.get("runs",s(&j.run,"id"))?;
            let mut a=tx.get("attempts",token)?;
            // A late callback must not retire an already recorded outcome.
            if a["status"]!="working" { return Ok(()); }
            let mut result=result.clone();
            if let Ok(data)=result.as_mut() {
                // A provider may have answered and settled before it reported
                // a blocker. Keep the receipt even when there is no answer to publish.
                if a["directSent"].is_i64() && data["directChargeMicros"].is_u64() {
                    a["directChargeMicros"]=data["directChargeMicros"].clone();
                }
                if data["usage"].is_object() || a["thread"].is_string() {
                    codex::usage::record(&mut a,&data["usage"],data["usageStatus"]=="reset");
                    data["usage"]=a["usage"].clone();
                    data["usageStatus"]=a["usageStatus"].clone();
                }
            } else if a["thread"].is_string() {
                codex::usage::recover(&mut a,&failure);
            }
            if (run["side"].is_object() || j.run["side"].is_object())
                && let Err(e) = crate::side::check_reply(tx, &j.run, &run)
            {
                // Preserve metering and evidence of progress, but don't
                // attach a late answer to an inaccessible source.
                a["text"] = Value::Null;
                result = Err(e.into());
            }
            let result=if plan::role(&task)=="planner"{
                result.and_then(|data|{j.check(tx)?;Ok(data)})
            }else{result};
            a["ended"]=json!(now());
            crate::background::limits::observe(tx,&a)?;
            let lease=tx.0.execute("DELETE FROM leases WHERE token=? AND owner=?",params![token,s(&task,"id")])?;
            let stale=lease==0||task["attempt"]!=token||task["revision"]!=j.task["revision"]||tx.get("projects",s(&j.project,"id"))?["permission"]!=j.project["permission"];
            if stale{
                a["status"]=json!("superseded");
                if let Ok(ref data)=result{for k in ["usage","context","cumulative","window","thread","text"]{if !data[k].is_null(){a[k]=data[k].clone();}}}
                tx.put("attempts",&a)?;
                if task["attempt"]==token&&matches!(s(&task,"status"),"redirecting"|"pausing"|"stopping"){
                    task["status"]=json!(match s(&task,"status"){"pausing"=>"paused","stopping"=>"cancelled",_=>"queued"});tx.put("tasks",&task)?;queue::aggregate(tx,&mut run)?;
                }
                return Ok(())
            }
            let committing=yes(&task,"committing");
            let result=if committing{result}else{result.and_then(|data|{
                plan::dependency::require(tx,&run)?;
                crate::projects::sessions::require(tx,&run)?;
                // Direct replies also cross this boundary, after metering and
                // settlement. Never turn a reported blocker into a fallback call.
                if routing::uses_model(j) && plan::role(&task) != "compact" {
                    blocked::text(s(&data,"text"))?;
                }
                Ok(data)
            })};
            let stopping=self.0.stopping.load(Ordering::Acquire)&&!committing;
            let result=if !stopping && task["status"]=="working" && plan::role(&task)=="planner" && result.is_ok(){
                // Roll back partial assignment rows if validation fails partway
                // through a proposal. The outer transaction can still record
                // the planner's failure and release its lease.
                let mut next=run.clone();
                tx.0.execute_batch("SAVEPOINT assignment_graph")?;
                let outcome=result.and_then(|mut data|{
                    next["connectorSource"]=a["connectorSource"].clone();
                    worker::complete_plan(tx,&task,&mut next,&mut data)?;
                    Ok(data)
                });
                if outcome.is_err(){
                    tx.0.execute_batch("ROLLBACK TO assignment_graph")?;
                }else{
                    run=next;
                }
                tx.0.execute_batch("RELEASE assignment_graph")?;
                outcome
            }else{result};
            let blocker=result.as_ref().err()
                .and_then(|e|e.downcast_ref::<blocked::Blocked>()).map(|e|e.kind);
            let (state,reason)=match s(&task,"status"){
                "stopping" if !committing=>("cancelled","Cancelled. Retained partial output.".to_owned()),
                "pausing" if !committing=>("paused","Paused at a checkpoint.".to_owned()),
                _ if stopping=>("interrupted","Stopped for Quit.".to_owned()),
                _=>match result{
                    Ok(mut data)=>{
                        if data["patch"].is_object() && task["apiCheckpoint"].is_string() {
                            task["apiCheckpoint"]=Value::Null;
                            task["apiContinuation"]=Value::Null;
                        }
                        for key in ["patch","review","candidate"]{if let Some(value)=data.as_object_mut().and_then(|v|v.remove(key)){task[key]=value;}}
                        let answer=s(&data,"text");
                        if matches!(plan::role(&task),"assistant"|"lead"|"coordinator"|"compact")||yes(&data,"informational"){
                            crate::context::record_reply(tx,&task,&run,&mut a,&json!({"id":id(),"project":run["project"],"chat":run["chat"],"branch":run["branch"],"revision":run["turn"],"run":run["id"],"role":"assistant","text":answer,"at":now()}))?;
                        }
                        task["connectorSource"]=a["connectorSource"].clone();
                        task["output"]=json!(answer.chars().take(64000).collect::<String>());
                        if data.get("context").is_some(){a["sampledAt"]=json!(now());}
                        a.as_object_mut().context("Invalid attempt")?.extend(data.as_object().context("Invalid result")?.clone());
                        ("completed","Finished".to_owned())
                    }
                    Err(e) if !committing && blocker.is_some()=>("blocked",e.to_string()),
                    Err(e) if !committing && e.is::<allowance::Wait>() && !run["hubSession"].is_string() && !task["worktree"].is_object()=>{
                        let wait=&e.downcast_ref::<allowance::Wait>().unwrap().0;
                        task["usageWait"]=wait.clone();
                        task["capacityAt"]=wait.get("checkAt").unwrap_or(&wait["resetAt"]).clone();
                        task["attempts"]=json!((n(&task,"attempts")-1).max(0));
                        a["deferred"]=json!(true);
                        ("queued",e.to_string())
                    }
                    Err(e) if !committing&&e.is::<routing::Hold>()=>{
                        // No lane was ever selected. Keep the approved one-shot
                        // handoff usable after the local setup is restored.
                        if task["researchReceipt"].is_object() && a["providerLane"].is_null()
                            && a["pid"].is_null() && a["usage"].is_null() && a["text"].is_null() {
                            task["attempts"]=json!((n(&task,"attempts")-1).max(0));
                            a["deferred"]=json!(true);
                        }
                        ("paused",e.to_string())
                    },
                    Err(e) if !committing && e.is::<codex::MissingModel>() && !before_model_start(&a) => {
                        task["nativeMissing"] = Value::Null;
                        ("paused", PARTIAL_HOLD.to_owned())
                    }
                    Err(e) if !committing&&!run["hubSession"].is_string()&&e.is::<codex::MissingModel>()=>{
                        task["nativeMissing"]=json!(e.downcast_ref::<codex::MissingModel>().unwrap().0);
                        ("blocked",e.to_string())
                    }
                    Err(e) if !committing&&e.is::<crate::game::Deferred>()&&n(&task,"timingWaits")<3=>{
                        let count=n(&task,"timingWaits")+1;
                        task["timingPending"]=json!(true);
                        task["timingWaits"]=json!(count);
                        task["retryAt"]=json!(now()+20_000*count*count);
                        a["deferred"]=json!(true);
                        ("queued",e.to_string())
                    }
                    Err(e) if !committing&&e.is::<crate::game::editor::InUse>()=>{
                        // Keep the accepted candidate and critic. Only recheck integration.
                        let delay=(n(&task,"editorDelay")*2).clamp(15_000,120_000);
                        task["editorDelay"]=json!(delay);
                        task["retryAt"]=json!(now()+delay);
                        a["deferred"]=json!(true);
                        ("queued",format!("{e} Checking again in {} seconds.",delay/1000))
                    }
                    Err(e) if run["hubSession"].is_string() => ("blocked",format!("Hub request stopped. Check the assignment before starting a fresh request. {}",secrets::redact(&e.to_string()))),
                    Err(e)=>{
                        let msg=secrets::redact(&format!("{e:#}"));
                        let lower=msg.to_lowercase();
                        let provider=e.is::<codex::ProviderFailure>();
                        let transient=lower.starts_with("benchmark waiting")||
                            (provider&&["temporarily unavailable","timed out","connection reset","disconnected","unavailable capacity","try again"].iter().any(|v|lower.contains(v)));
                        let hold=if committing||!provider{None}else{crate::background::limits::exhausted(tx,&mut task,&run,&msg,now())?};
                        if hold.is_some() {
                            allowance::bind_selected(&mut task, &a);
                        }
                        if !committing && task["role"]=="implementer" && task["worktree"].is_object() && (transient||hold.is_some()){
                            ("blocked", format!("Automatic retry stopped. Inspect the retained worker files before continuing. {msg}"))
                        }else if !committing && provider && has_partial_work(&a) && (transient||hold.is_some()) {
                            ("paused", format!("{PARTIAL_HOLD} {msg}"))
                        }else if let Some(wait)=hold{
                            task["capacityAt"]=json!(wait.until);
                            ("queued",wait.reason)
                        }else if transient&&!committing&&n(&task,"attempts")<3{
                            task["retryAt"]=json!(now()+15000*n(&task,"attempts"));("queued",format!("Retry scheduled. {msg}"))
                        }else{("blocked",msg)}
                    }
                }
            };
            task["committing"]=json!(false);
            if state=="blocked" && let Some(kind)=blocker {
                a["blockedKind"]=json!(kind);
                task["blockedKind"]=json!(kind);
            }
            if state=="completed"{task["retryCollection"]=Value::Null;task["usageWait"]=Value::Null;}
            a["status"]=json!(if yes(&a,"deferred"){"deferred"}else if state=="queued"{"failed"}else{state});
            a["reason"]=json!(reason);
            task["status"]=json!(state);task["reason"]=json!(reason);task["updated"]=json!(now());
            crate::background::limits::observe(tx,&a)?;
            tx.put("attempts",&a)?;tx.put("tasks",&task)?;
            queue::aggregate(tx,&mut run)?;
            if task["usageWait"].is_object(){plan::checkpoint(tx,&run)?;}
            if state=="queued"&&run["status"]=="queued"{
                run["reason"]=task["reason"].clone();run["capacityAt"]=task["capacityAt"].clone();
                tx.put("runs",&run)?;
            }
            tx.audit(&a,state,&reason)?;
            Ok(())
        })
    }
    pub fn shutdown(&self) -> Result<()> {
        self.shutdown_with_progress(|_| {})
    }
    pub(crate) fn shutdown_with_progress(&self, progress: impl Fn(&'static str)) -> Result<()> {
        self.0.stopping.store(true, Ordering::Release);
        progress("Stopping terminal sessions");
        self.0.terminals.stop(None);
        progress("Waiting for worker checkpoints and child jobs");
        let handles = std::mem::take(
            &mut *self
                .0
                .threads
                .lock()
                .map_err(|_| anyhow::anyhow!("Worker registry unavailable"))?,
        );
        for handle in handles {
            let _ = handle.join();
        }
        supervised::edit::reap(self, true)?;
        progress("Saving worker receipts");
        let recovery = self.retry_completions(true);
        progress("Flushing workspace database");
        self.db()?
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        recovery
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timeline_links_worker_observations_without_duplicate_completions() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let h = Harness::open(tmp.path())?;
        let project = h.snapshot()?["projects"][0]["id"].clone();
        h.apply(serde_json::from_value(json!({"id":"first","project":project,"chat":"demo","branch":"main","expected":0,"action":{"kind":"send","text":"PRIVATE request","options":{"mode":"solo","access":"read"}}}))?)?;
        let worker = h
            .write(|tx| queue::claim(tx, 0))?
            .context("Missing worker")?;
        h.progress(
            &worker,
            Progress::Activity(
                "command_execution · started".into(),
                "PRIVATE command".into(),
            ),
        )?;
        h.progress(
            &worker,
            Progress::Metrics(
                json!({"recent":[{"tool":"git","ms":65,"failed":true,"repeated":false}]}),
            ),
        )?;
        h.progress(
            &worker,
            Progress::Activity(
                "command_execution · completed".into(),
                "PRIVATE output".into(),
            ),
        )?;
        h.progress(&worker, Progress::Output("PRIVATE message".into()))?;
        h.progress(
            &worker,
            Progress::Load(json!({"cpuMs":42,"frame":2,"frames":7})),
        )?;
        h.progress(&worker, Progress::Usage(json!({"total_tokens":503})))?;
        h.finish(&worker, Err(anyhow::anyhow!("PRIVATE synthetic failure")))?;
        let page = timeline::page(
            &h,
            project.as_str().unwrap(),
            "demo",
            "main",
            s(&worker.run, "id"),
            Some(s(&worker.task, "id")),
            None,
            60,
        )?;
        assert!(!page.to_string().contains("PRIVATE"));
        let rows = page["events"].as_array().unwrap();
        let commands = rows
            .iter()
            .filter(|r| r["kind"] == "command")
            .collect::<Vec<_>>();
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0]["status"], "failed");
        assert_eq!(commands[0]["attempt"], worker.attempt["id"]);
        assert_eq!(commands[0]["ms"], 65);
        assert_eq!(commands[1]["status"], "running");
        assert!(rows.iter().any(|r| r["label"] == "Worker update"));
        assert!(rows.iter().any(|r| r["frame"] == 2 && r["cpuMs"] == 42));
        assert!(rows.iter().any(|r| r["tokens"] == 503));
        assert!(
            rows.iter()
                .any(|r| r["kind"] == "attempt" && r["status"] == "blocked")
        );
        Ok(())
    }
    #[test]
    fn live_provider_windows_hold_new_dispatch_before_completion() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let h = Harness::open(tmp.path())?;
        let p = h.snapshot()?["projects"][0]["id"].clone();
        h.apply(serde_json::from_value(json!({"id":"start","project":p,"chat":"one","branch":"b","expected":0,"action":{"kind":"send","text":"Inspect the two proposals","options":{"mode":"swarm","count":2}}}))?)?;
        let first = h
            .write(|tx| queue::claim(tx, 0))?
            .context("Missing first worker")?;
        h.write(|tx| {
            let mut settings = tx.get("settings", "global")?;
            settings["usagePlan"] = json!({"mode":"custom","assigned":{"reserve":15}});
            tx.put("settings", &settings)
        })?;
        h.progress(&first, Progress::Usage(json!({"total_tokens":620})))?;
        let reset = now() + 600000;
        h.progress(
            &first,
            Progress::Usage(json!({"limits":{"primary":{"used_percent":90,"resets_at":reset}}})),
        )?;
        h.write(|tx| {
            let live = tx.get("attempts", s(&first.attempt, "id"))?;
            assert_eq!(live["usage"], json!({"total_tokens":620}));
            assert_eq!(live["status"], "working");
            assert_eq!(
                tx.get("capacity", "windows")?["limits"]["primary"]["used_percent"],
                90
            );
            assert!(queue::claim(tx, 1)?.is_none());
            assert_eq!(plan::for_run(tx, &first.run)?[1]["capacityAt"], reset);
            Ok(())
        })
    }
    #[test]
    fn unavailable_native_mode_holds_only_one_worker_until_explicit_change() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let h = Harness::open(tmp.path())?;
        let p = h.snapshot()?["projects"][0]["id"].clone();
        let send = |rev: i64, action: Value| {
            h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"one","branch":"b","expected":rev,"action":action}))?)
        };
        send(
            0,
            json!({"kind":"send","text":"Inspect in parallel","options":{"mode":"swarm","count":2,"workerModes":{"1":"persistent","2":"standard"}}}),
        )?;
        let claim = || h.write(|tx| queue::claim(tx, 0))?.context("Missing worker");
        let one = claim()?;
        let two = claim()?;
        assert_eq!(one.attempt["resolvedMode"], "persistent");
        assert!(one.attempt["effort"].is_null());
        let missing = codex::check_native(Some(
            &json!({"slug":codex::MODEL,"supported_reasoning_levels":[{"effort":"max"}]}),
        ))
        .unwrap_err();
        h.finish(&one, Err(missing))?;
        h.progress(&two, Progress::Poll)?;
        h.finish(&two, Ok(json!({"text":"Supporting checks completed."})))?;
        let snap = h.snapshot()?;
        assert_eq!(snap["tasks"][0]["status"], "blocked");
        assert_eq!(snap["tasks"][1]["status"], "completed");
        assert!(h.write(|tx| queue::claim(tx, 0))?.is_none());
        send(
            1,
            json!({"kind":"setMode","task":one.task["id"],"revision":1,"mode":"standard"}),
        )?;
        let retry = claim()?;
        assert_eq!(retry.attempt["resolvedMode"], "standard");
        assert_eq!(retry.attempt["effort"], "medium");
        assert_ne!(retry.attempt["scope"], one.attempt["scope"]);
        assert_eq!(retry.task["id"], one.task["id"]);
        Ok(())
    }
    #[test]
    fn peer_fact_preserves_live_render_and_deterministic_failure_stays_blocked() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let h = Harness::open(&tmp.path().join("fixture"))?;
        let repo = tmp.path().join("project");
        std::fs::create_dir(&repo)?;
        let p = h.write(|tx| crate::projects::add(tx, repo.to_str().unwrap(), h.profile()))?;
        h.set_trust(p.as_str().unwrap(), 1, true)?;
        h.apply(serde_json::from_value(json!({"id":"start","project":p,"chat":"one","branch":"b","expected":0,"action":{"kind":"send","text":"Create original media","options":{"mode":"swarm","count":2,"access":"write","assignments":[
            {"objective":"Create an original 3D scene from scratch","paths":["scene.blend"]},
            {"objective":"Write a note","paths":["guide.md"]}
        ]}}}))?)?;
        let claim = || h.write(|tx| queue::claim(tx, 0))?.context("Missing worker");
        let render = claim()?;
        let peer = claim()?;
        assert_eq!(render.attempt["resolvedMode"], "persistent");
        assert_eq!(peer.attempt["resolvedMode"], "standard");
        assert_eq!(peer.attempt["effort"], "medium");
        h.progress(
            &peer,
            Progress::Output("@worker 1: Reference width is 1280.".into()),
        )?;
        h.progress(&render, Progress::Poll)?;
        h.finish(
            &render,
            Err(anyhow::anyhow!(
                "Unsupported encoder. Stopped after two identical failures."
            )),
        )?;
        h.write(|tx| {
            let held = tx.get("tasks", s(&render.task, "id"))?;
            assert_eq!(held["attempts"], 1);
            assert_eq!(held["status"], "blocked");
            assert_eq!(tx.list("inbox")?[0]["status"], "recorded");
            assert!(queue::claim(tx, 1)?.is_none());
            Ok(())
        })
    }
    #[test]
    fn live_handoff_redirects_just_the_owner_and_acknowledges_once() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let h = Harness::open(tmp.path())?;
        let p = h.snapshot()?["projects"][0]["id"].clone();
        h.apply(serde_json::from_value(json!({"id":"start","project":p,"chat":"one","branch":"b","expected":0,"action":{"kind":"send","text":"Inspect in parallel","options":{"mode":"swarm","count":3}}}))?)?;
        let claim = || h.write(|tx| queue::claim(tx, 0))?.context("Missing worker");
        let sender = claim()?;
        let receiver = claim()?;
        let third = claim()?;
        assert_eq!(sender.attempt["resolvedMode"], "standard");
        assert_eq!(sender.attempt["effort"], "medium");
        for _ in 0..2 {
            h.progress(
                &sender,
                Progress::Output("@worker 2: Use the documented grid size in layout.md.".into()),
            )?;
        }
        h.progress(&third, Progress::Poll)?;
        assert!(h.progress(&receiver, Progress::Poll).is_err());
        h.finish(&receiver, Ok(json!({"text":"stale"})))?;
        let next = claim()?;
        assert_eq!(next.task["id"], receiver.task["id"]);
        assert_eq!(next.task["revision"], 2);
        let prompt = h.turn(&next, None, false)?;
        assert_eq!(
            prompt
                .text
                .matches("Use the documented grid size in layout.md.")
                .count(),
            1
        );
        h.progress(&next, Progress::Thread(id()))?;
        let snap = h.snapshot()?;
        assert_eq!(snap["inbox"].as_array().unwrap().len(), 1);
        assert_eq!(snap["inbox"][0]["status"], "applied");
        assert_eq!(snap["attempts"][1]["status"], "superseded");
        assert!(snap["tasks"][1]["output"].is_null());
        assert_eq!(snap["tasks"][2]["revision"], 1);
        Ok(())
    }
}

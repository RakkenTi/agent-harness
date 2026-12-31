use super::*;

fn text_entry(v: &Value) -> Result<()> {
    ensure!(
        v.as_object().is_some_and(|m| m.len() == 3)
            && ["title", "note", "body"]
                .iter()
                .all(|k| v[*k]
                    .as_str()
                    .is_some_and(|t| t.chars().count() <= 2400 && secrets::redact(t) == t)),
        "Writing contains an unsupported or private field."
    );
    Ok(())
}
fn approved(v: &Value, k: &str, version: i64) -> Result<Value> {
    mapping(k)?;
    ensure!(
        v["key"] == k && v["version"] == version && v["status"] == "Approved",
        "Writer revision changed. Read the current entry."
    );
    text_entry(&v["source"])?;
    text_entry(&v["approved"])?;
    Ok(json!({"key":k,"revision":version,"before":v["source"],"after":v["approved"]}))
}
fn enqueue_change(tx: &Tx, p: &Value, change: &mut Value) -> Result<()> {
    let k = s(change, "key");
    let path = mapping(k)?;
    available(tx, p, n(p, "permission"), Operation::IsolatedEdit)?;
    ensure!(
        yes(p, "git") && change["run"].is_null(),
        "Select an unassigned mapped revision in a Git project."
    );
    let manual = tx
        .find("approvals", s(change, "authorization"))?
        .is_some_and(|g| {
            g["project"] == p["id"]
                && g["source"] == "desktop"
                && g["revision"] == change["revision"]
                && g["digest"] == change["digest"]
                && g["status"] == "accepted"
                && g["operation"]
                    == if yes(change, "impact") {
                        "gameplayImpact"
                    } else {
                        "applyRevision"
                    }
        });
    ensure!(
        manual || (!yes(change, "impact") && yes(p, "applyWriting")),
        "Automatic application disabled. Review this revision first."
    );
    let objective = format!(
        "Integrate the exact writer-approved text for {k}, revision {}. Preserve IDs, order, all other entries and writing approvals.",
        n(change, "revision")
    );
    let opts = crate::Options {
        mode: "solo".into(),
        access: "write".into(),
        route: "queue".into(),
        paths: vec![path.into()],
        priority: "high".into(),
        ..Default::default()
    };
    let mut r = plan::internal(tx, p, &objective, &opts, "writer")?;
    r["writerChange"] = change["id"].clone();
    r["connectorSources"] = json!([k]);
    r["writing"] = json!("writer_approved");
    change["run"] = r["id"].clone();
    change["status"] = json!("assigned");
    tx.put("runs", &r)?;
    tx.audit(
        &r,
        "Approved writing",
        "Scoped literal replacement queued. Verification and independent review still required.",
    )
}
// A worker that has already seen a superseded card cannot carry its session
// or its prior verdict into the new plan. Unlinked runs keep their leases.
pub(super) fn refresh_inputs(tx: &Tx, project: &str, disconnected: bool) -> Result<()> {
    if disconnected {
        // Keep the user's conversation history. Retire only the provider's
        // private continuation and the no-longer-authorized source cache.
        for mut attempt in tx.scoped("attempts", project, None)? {
            if attempt["status"] == "completed"
                && matches!(s(&attempt, "role"), "assistant" | "compact")
            {
                attempt["continuityValid"] = json!(false);
                tx.put("attempts", &attempt)?;
            }
        }
        for cache in tx.scoped("connectorContext", project, None)? {
            tx.remove("connectorContext", s(&cache, "id"))?;
        }
    }
    for mut r in tx.scoped("runs", project, None)? {
        if !crate::intent::active(s(&r, "status")) && r["status"] != "blocked" {
            continue;
        }
        let mut changed =
            disconnected && (r["connectorChecked"].is_number() || r["writerChange"].is_string());
        for dep in r["connectorInputs"].as_array().into_iter().flatten() {
            let current = tx.find("connector", s(dep, "id"))?;
            changed |= current
                .is_none_or(|v| yes(&v, "removed") || v["fingerprint"] != dep["fingerprint"]);
        }
        if !changed {
            continue;
        }
        let all = plan::for_run(tx, &r)?;
        if all.iter().any(|t| yes(t, "committing")) {
            continue;
        }
        let why = if disconnected {
            "Connector permissions changed. Review access and retry."
        } else {
            "Linked Connector content changed. Rechecking affected work."
        };
        let roots = all
            .iter()
            .filter(|t| t["role"] != "planner" || t["status"] != "completed")
            .map(|t| s(t, "id").into())
            .collect();
        let affected = plan::invalidate(tx, &r, &roots, why)?;
        for mut task in plan::for_run(tx, &r)?
            .into_iter()
            .filter(|t| affected.contains(s(t, "id")))
        {
            task["worker"] = json!(id());
            if disconnected && !matches!(s(&task, "status"), "stopping" | "cancelled") {
                task["status"] = json!(if task["status"] == "redirecting" {
                    "pausing"
                } else {
                    "paused"
                });
            }
            tx.put("tasks", &task)?;
        }
        r["revision"] = json!(n(&r, "revision") + 1);
        r["technical"] = json!("pending");
        for k in [
            "connectorChecked",
            "connectorInputs",
            "connectorCards",
            "connectorSources",
            "connectorRevision",
        ] {
            r[k] = Value::Null;
        }
        tx.remove("connectorContext", s(&r, "id"))?;
        crate::scheduler::aggregate(tx, &mut r)?;
        tx.audit(&r, "Connector reference changed", why)?;
    }
    Ok(())
}
fn invalidate(tx: &Tx, project: &str, reference: &str) -> Result<()> {
    for mut memo in tx
        .scoped("memory", project, None)?
        .into_iter()
        .filter(|m| s(m, "source").contains(reference))
    {
        memo["stale"] = json!(true);
        tx.put("memory", &memo)?;
    }
    for mut decision in tx
        .scoped("decisions", project, None)?
        .into_iter()
        .filter(|d| {
            d["lore"]
                .as_array()
                .is_some_and(|a| a.iter().any(|k| k == reference))
        })
    {
        decision["needsReview"] = json!(true);
        tx.put("decisions", &decision)?;
        if let Some(entries) = decision["evidence"].as_array() {
            for entry in entries.iter().filter_map(Value::as_str) {
                if let Some(mut e) = tx.find("evidence", entry)? {
                    e["status"] = json!("stale");
                    e["reason"] = json!(
                        "Linked writer revision changed. Recheck dependent assets and behavior."
                    );
                    tx.put("evidence", &e)?;
                }
            }
        }
    }
    Ok(())
}
fn hold_old(tx: &Tx, project: &str, k: &str, version: i64, status: &str) -> Result<()> {
    for mut prior in tx
        .scoped("writing", project, None)?
        .into_iter()
        .filter(|a| a["key"] == k)
    {
        if prior["kind"] == "proposal" {
            if matches!(status, "Rejected" | "Returned") && prior["status"] == "submitted" {
                prior["status"] = json!("rejected");
                tx.put("writing", &prior)?;
            }
            continue;
        }
        if n(&prior, "revision") == version && status == "Approved" {
            continue;
        }
        if matches!(
            s(&prior, "status"),
            "integrated" | "superseded" | "rejected"
        ) {
            continue;
        }
        if let Some(mut r) = tx.find("runs", s(&prior, "run"))? {
            if crate::intent::active(s(&r, "status")) {
                for mut t in plan::for_run(tx, &r)?
                    .into_iter()
                    .filter(|t| crate::intent::active(s(t, "status")) && !yes(t, "committing"))
                {
                    t["status"] = json!("cancelled");
                    t["revision"] = json!(n(&t, "revision") + 1);
                    t["reason"] = json!("Superseded writer revision.");
                    tx.put("tasks", &t)?;
                }
                crate::scheduler::aggregate(tx, &mut r)?;
            }
            r["writing"] = json!(if status == "Integrated" {
                "integrated"
            } else {
                "superseded"
            });
            tx.put("runs", &r)?;
        }
        prior["status"] = json!(if status == "Integrated" {
            "integrated"
        } else {
            "superseded"
        });
        tx.put("writing", &prior)?;
    }
    Ok(())
}

impl Harness {
    pub(super) fn poll_connector(&self, p: &Value, source: &dyn Source, at: i64) -> Result<Value> {
        let pid = s(p, "id");
        let before = n(&self.project(pid)?, "connectorLast");
        let permission = n(p, "permission");
        let read = |action| {
            self.write(|tx| available(tx, p, permission, Operation::ConnectorRead))?;
            ensure!(
                !self.0.stopping.load(Ordering::Acquire),
                "Connector check stopped."
            );
            source.read(action)
        };
        let pending = read(Read::Pending)?;
        ensure!(
            yes(&pending, "pending"),
            "Connector does not support the pending Board view."
        );
        let mut rows = vec![];
        let mut seen = BTreeSet::new();
        let mut changes = Vec::new();
        let old = self.write(|tx| tx.scoped("connector", pid, None))?;
        for (area, field, response) in [
            ("board", "tasks", pending),
            ("queue", "requests", read(Read::Queue)?),
            ("design", "designs", read(Read::Designs)?),
            ("writing", "entries", read(Read::Library)?),
        ] {
            let list = response[field]
                .as_array()
                .context("Incomplete Connector index.")?;
            ensure!(list.len() <= 50_000, "Connector index is too large.");
            for item in list {
                let k = s(item, "key");
                if k.starts_with("book/") {
                    continue;
                }
                let mut row = card(area, pid, item)?;
                ensure!(
                    seen.insert(s(&row, "id").to_owned()),
                    "Duplicate Connector identifier. No data applied."
                );
                let previous = old.iter().find(|v| v["id"] == row["id"]);
                if previous
                    .is_some_and(|v| v["fingerprint"] == row["fingerprint"] && !yes(v, "removed"))
                {
                    row = previous.unwrap().clone();
                } else {
                    row["at"] = json!(at);
                    if area == "board" {
                        let detail = read(Read::Task(n(item, "id")))?;
                        ensure!(
                            detail["id"] == item["id"]
                                && detail["state"] == "Done"
                                && item["updated"] == detail["updated"],
                            "Board changed during refresh."
                        );
                        for f in [
                            "entry__key",
                            "design__key",
                            "snapshot",
                            "state",
                            "entry_version",
                            "design_version",
                        ] {
                            row[f] = detail[f].clone();
                        }
                    }
                }
                if area == "writing" && row["status"] == "Approved" && mapping(k).is_ok() {
                    let token = key(pid, "approved", &format!("{k}/{}", n(&row, "version")));
                    let existing = self.write(|tx| tx.find("writing", &token))?;
                    if existing.is_none() {
                        let v = read(Read::Writing(k.into()))?;
                        let patch = approved(&v, k, n(&row, "version"))?;
                        if patch["before"] != patch["after"] {
                            changes.push((token, patch));
                        }
                    }
                }
                rows.push(row);
            }
        }
        self.write(|tx|{
            available(tx,p,permission,Operation::ConnectorRead)?;
            let mut project=tx.get("projects",pid)?;
            ensure!(n(&project,"connectorLast")==before,"A newer Connector check finished first. Refresh this view.");
            let mut updated=0;
            for row in &rows{
                if !old.iter().any(|v|v==row){
                    updated+=1;
                    if row["lane"]=="writing"{
                        let k=s(row,"key");
                        hold_old(tx,pid,k,n(row,"version"),s(row,"status"))?;
                        if old.iter().any(|v|v["id"]==row["id"]){invalidate(tx,pid,k)?;}
                    }
                    tx.put("connector",row)?;
                }
            }
            for mut row in old.into_iter().filter(|v|!seen.contains(s(v,"id"))&&!yes(v,"removed")){
                updated+=1;row["removed"]=json!(true);
                if row["lane"]=="writing"{hold_old(tx,pid,s(&row,"key"),-1,"unavailable")?;invalidate(tx,pid,s(&row,"key"))?;}
                tx.put("connector",&row)?;
            }
            for (token,patch) in &changes{
                if tx.find("writing",token)?.is_some(){continue;}
                let impact=sensitive_impact(&patch["before"],&patch["after"]);
                let mut item=json!({"id":token,"project":pid,"kind":"revision","key":patch["key"],"revision":patch["revision"],"at":at,"status":if impact{"needs_decision"}else{"waiting"},"impact":impact,"digest":hash(serde_json::to_vec(patch)?),"paths":[mapping(s(patch,"key"))?]});
                tx.put("connectorPrivate",&json!({"id":token,"project":pid,"patch":patch}))?;
                if !impact&&yes(p,"applyWriting")&&yes(p,"git")&&Policy::load(tx,p,None)?.require(Operation::IsolatedEdit,false).is_ok(){
                    enqueue_change(tx,p,&mut item)?;
                }
                tx.put("writing",&item)?;
            }
            if yes(p,"applyWriting")&&yes(p,"git")&&Policy::load(tx,p,None)?.require(Operation::IsolatedEdit,false).is_ok(){
                for mut item in tx.scoped("writing",pid,None)?.into_iter().filter(|v|v["kind"]=="revision"&&v["status"]=="waiting"&&v["run"].is_null()&&!yes(v,"impact")){
                    enqueue_change(tx,p,&mut item)?;tx.put("writing",&item)?;
                }
            }
            if updated>0{refresh_inputs(tx,pid,false)?;}
            project["connectorLast"]=json!(at);project["connectorDue"]=json!(at+n(p,"connectorInterval").clamp(1,1440)*60000);project["connectorError"]=Value::Null;project["connectorFailures"]=json!(0);
            tx.put("projects",&project)?;
            if updated>0{tx.audit(&json!({"project":pid}),"Connector updated",&format!("{updated} changed entries. {} writer revisions detected.",changes.len()))?;}
            Ok(json!({"changed":updated,"at":at,"count":rows.len()}))
        })
    }
    pub(super) fn detail(&self, p: &Value, source: &dyn Source, item: &str) -> Result<Value> {
        let row = self.write(|tx| tx.get("connector", item))?;
        ensure!(
            row["project"] == p["id"] && !yes(&row, "removed"),
            "Refresh the current Connector item."
        );
        let k = s(&row, "reference");
        let data = match s(&row, "lane") {
            "board" => source.read(Read::Task(k.parse()?))?,
            "queue" => source.read(Read::Request(k.parse()?))?,
            "writing" => source.read(Read::Writing(k.into()))?,
            "design" => source.read(Read::Design(k.into()))?,
            _ => bail!("Unknown Connector area."),
        };
        self.write(|tx| available(tx, p, n(p, "permission"), Operation::ConnectorRead))?;
        let mut result = match s(&row, "lane") {
            "board" => {
                ensure!(
                    data["snapshot"] == row["snapshot"] && data["id"] == k.parse::<i64>()?,
                    "Card changed. Refresh the Board first."
                );
                fields(
                    &data,
                    &[
                        "title",
                        "description",
                        "state",
                        "priority",
                        "feedback",
                        "comments",
                        "entry__key",
                        "design__key",
                        "snapshot",
                    ],
                )
            }
            "queue" => {
                ensure!(
                    data["revision"] == row["revision"] && data["id"] == k.parse::<i64>()?,
                    "Request changed. Refresh Queue first."
                );
                fields(
                    &data,
                    &[
                        "key",
                        "summary",
                        "criteria",
                        "state",
                        "worker",
                        "revision",
                        "edition",
                        "reviewer",
                        "discussion",
                        "references",
                        "stale",
                        "commit",
                    ],
                )
            }
            "writing" => {
                ensure!(
                    data["key"] == k && data["version"] == row["version"],
                    "Writer revision changed. Refresh first."
                );
                let mut value = fields(&data, &["key", "version", "status", "kind", "context"]);
                if matches!(s(&data, "status"), "Approved" | "Integrated") {
                    value["approved"] = data["approved"].clone();
                }
                value
            }
            _ => {
                ensure!(
                    data["key"] == k && data["version"] == row["version"],
                    "Design reference changed. Refresh first."
                );
                fields(&data, &["key", "version", "source", "writing"])
            }
        };
        result["history"] = json!(
            data["history"]
                .as_array()
                .into_iter()
                .flatten()
                .take(40)
                .map(|v| fields(v, &["number", "event", "status", "created"]))
                .collect::<Vec<_>>()
        );
        let text = secrets::redact(&serde_json::to_string(&result)?);
        ensure!(
            text.len() <= 512 * 1024,
            "Narrow the selected Connector record."
        );
        serde_json::from_str(&text).context("Private reference data was withheld.")
    }
    pub(super) fn approve_impact(
        &self,
        p: &Value,
        a: &ConnectorAction,
        request: &str,
    ) -> Result<Value> {
        self.write(|tx|{
            let mut item=tx.get("writing",&a.item)?;
            let significant=a.op=="approveImpact";
            ensure!(significant||a.op=="applyRevision","Choose an explicit writing action.");
            let status=if significant{"needs_decision"}else{"waiting"};
            ensure!(item["project"]==p["id"]&&item["kind"]=="revision"&&item["status"]==status&&yes(&item,"impact")==significant&&item["key"]==a.key&&n(&item,"revision")==a.version,"Review the outstanding decision for this revision.");
            tx.put("approvals",&json!({"id":request,"project":p["id"],"operation":if significant{"gameplayImpact"}else{"applyRevision"},"source":"desktop","revision":a.version,"digest":item["digest"],"status":"accepted","at":now()}))?;
            item["authorization"]=json!(request);
            enqueue_change(tx,p,&mut item)?;
            tx.put("writing",&item)?;Ok(item)
        })
    }
    pub(super) fn proposal(&self, p: &Value, a: &ConnectorAction) -> Result<Value> {
        let pid = s(p, "id");
        self.write(|tx|{
            if a.op=="reject"{
                let mut v=tx.get("writing",&a.item)?;
                ensure!(v["project"]==pid&&v["kind"]=="proposal","Only a local proposal can be marked rejected.");
                v["status"]=json!("rejected");tx.put("writing",&v)?;return Ok(v)
            }
            valid_key(&a.key)?;
            ensure!(!a.key.starts_with("book/")&&a.paths.len()<=80&&a.summary.len()<=3500&&!a.summary.trim().is_empty()&&secrets::redact(&a.summary)==a.summary,"Choose a non-private workshop or design key and brief proposal.");
            for path in &a.paths{projects::validate_relative(path)?;}
            let fingerprint=hash(a.summary.split_whitespace().collect::<Vec<_>>().join(" "));
            let id=key(pid,"proposal",&format!("{}/{fingerprint}",a.key));
            if let Some(prior)=tx.find("writing",&id)?{
                ensure!(prior["status"]!="rejected","The writer rejected this material. Revise it before resubmitting.");
                return Ok(prior);
            }
            let v=json!({"id":id,"project":pid,"key":a.key,"kind":"proposal","summary":a.summary,"status":"provisional","digest":fingerprint,"paths":a.paths,"run":a.run,"at":now()});
            if !a.run.is_empty(){
                let mut r=tx.get("runs",&a.run)?;
                ensure!(r["project"]==pid,"Choose related work in this project.");
                r["writing"]=json!("provisional");
                tx.put("runs",&r)?;
            }
            tx.put("writing",&v)?;tx.audit(&v,"Writing proposal","Saved locally for writer review. No approval or public announcement.")?;Ok(v)
        })
    }
    pub(crate) fn apply_writer_patch(&self, p: &Value, run: &Value, tree: &Path) -> Result<String> {
        let bridge = Bridge::active(p)?;
        let patch = self.check_writing(p, run, &bridge)?;
        let preview = bridge.patch(tree, &patch, false)?;
        self.write(|tx| available(tx, p, n(p, "permission"), Operation::IsolatedEdit))?;
        let receipt = bridge.patch(tree, &patch, true)?;
        ensure!(
            receipt["diff"] == preview["diff"],
            "Writing patch differs from preview."
        );
        Ok(format!(
            "Applied one reviewed literal mapping for {}. Verified all {} entries in order. Diff {}.",
            s(&patch, "key"),
            receipt["inventory"],
            s(&receipt, "diff")
        ))
    }
    pub(super) fn check_writing(
        &self,
        p: &Value,
        run: &Value,
        source: &dyn Source,
    ) -> Result<Value> {
        let change = self.write(|tx| {
            available(tx, p, n(p, "permission"), Operation::ConnectorRead)?;
            let row = tx.get("writing", s(run, "writerChange"))?;
            ensure!(
                row["project"] == p["id"] && row["run"] == run["id"] && row["status"] == "assigned",
                "Writing assignment superseded."
            );
            if yes(&row, "impact") || row["authorization"].is_string() {
                let a = tx.get("approvals", s(&row, "authorization"))?;
                ensure!(
                    a["project"] == p["id"]
                        && a["status"] == "accepted"
                        && a["operation"]
                            == (if yes(&row, "impact") {
                                "gameplayImpact"
                            } else {
                                "applyRevision"
                            })
                        && a["revision"] == row["revision"]
                        && a["digest"] == row["digest"]
                        && a["source"] == "desktop",
                    "Gameplay decision is missing."
                );
            } else {
                ensure!(
                    yes(p, "applyWriting"),
                    "Automatic application disabled. Review this revision first."
                );
            }
            let patch = tx.get("connectorPrivate", s(&row, "id"))?["patch"].clone();
            ensure!(
                hash(serde_json::to_vec(&patch)?) == s(&row, "digest"),
                "Approved text comparison changed."
            );
            Ok(patch)
        })?;
        let k = s(&change, "key");
        let live = approved(
            &source.read(Read::Writing(k.into()))?,
            k,
            n(&change, "revision"),
        )?;
        ensure!(
            live == change,
            "The reviewed writing changed before integration. Refresh Connector."
        );
        Ok(change)
    }
}

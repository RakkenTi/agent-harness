use super::*;
use crate::integration;

fn verified(tx: &Tx, p: &Value, run: &str) -> Result<Value> {
    run_access(tx, p, run, Operation::ConnectorRead)?;
    let r = tx.get("runs", run)?;
    ensure!(
        r["project"] == p["id"]
            && r["permission"] == p["permission"]
            && r["technical"] == "verified"
            && integration::is_sha(s(&r, "commit")),
        "Choose a technically verified run under the current project permissions."
    );
    let found = tx.scoped("receipts", s(p, "id"), None)?.iter().any(|t| {
        t["kind"] == "integration"
            && t["run"] == run
            && t["commit"] == r["commit"]
            && t["tree"] == r["testedTree"]
    });
    ensure!(found, "Missing receipt for the tested integration commit.");
    let checks = tx
        .scoped("evidence", s(p, "id"), None)?
        .into_iter()
        .filter(|e| {
            e["run"] == run
                && e["tree"] == r["testedTree"]
                && e["revision"] == r["revision"]
                && e["status"] != "stale"
        })
        .collect::<Vec<_>>();
    ensure!(
        !checks.is_empty()
            && checks
                .iter()
                .all(|e| e["status"] == "passed" && yes(e, "accessible")),
        "Missing current test evidence."
    );
    Ok(
        json!({"commit":r["commit"],"tree":r["testedTree"],"summary":checks.iter().map(|e|s(e,"kind")).collect::<Vec<_>>().join(", "),"objective":r["objective"],"change":r["writerChange"]}),
    )
}
fn validate_text(s: &str, max: usize) -> Result<()> {
    ensure!(
        !s.trim().is_empty() && s.len() <= max && !s.contains('\0') && secrets::redact(s) == s,
        "Supply a brief, non-private message."
    );
    Ok(())
}
fn verify_discussion(source: &dyn Source, row: &Value) -> Result<Value> {
    let number = s(row, "reference").parse::<i64>()?;
    let data = source.read(Read::Task(number))?;
    ensure!(
        data["id"] == number
            && data["state"] == "Done"
            && data["snapshot"] == row["snapshot"]
            && !s(row, "snapshot").is_empty(),
        "The Board discussion or a linked revision changed. Refresh and review the result again."
    );
    if let Some(k) = data["entry__key"].as_str() {
        let entry = source.read(Read::Writing(k.into()))?;
        ensure!(
            entry["key"] == k && entry["version"] == data["entry_version"],
            "Linked writing changed."
        );
    }
    if let Some(k) = data["design__key"].as_str() {
        let design = source.read(Read::Design(k.into()))?;
        ensure!(
            design["key"] == k && design["version"] == data["design_version"],
            "Linked design changed."
        );
        let queue = source.read(Read::Queue)?;
        for q in queue["requests"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|q| q["key"] == k)
        {
            let request = source.read(Read::Request(n(q, "id")))?;
            ensure!(
                request["revision"] == q["revision"] && request["key"] == k,
                "Related request changed."
            );
        }
    }
    Ok(data)
}
fn confirmed(source: &dyn Source, kind: &str, payload: &Value) -> Result<Option<Value>> {
    let number = n(payload, "id");
    let actor = format!("Agent · {}", s(payload, "worker"));
    let proof = match kind {
        "feedback" => {
            let task = source.read(Read::Task(number))?;
            let mut expected = format!("{}\n{}", s(payload, "outcome"), s(payload, "summary"));
            if payload["outcome"] == "Integrated" {
                expected.push_str(&format!(
                    "\nIn game · {}\nVerified · {}\nCommit · {}",
                    s(payload, "where"),
                    s(payload, "tests"),
                    s(payload, "commit")
                ));
            }
            if task["id"] != number
                || task["feedback"] != payload["outcome"]
                || !task["comments"].as_array().is_some_and(|comments| {
                    comments
                        .iter()
                        .any(|c| c["author"] == actor && c["text"] == expected)
                })
            {
                return Ok(None);
            }
            let list = source.read(Read::Pending)?;
            if !yes(&list, "pending") {
                return Ok(None);
            }
            let pending = list["tasks"]
                .as_array()
                .context("Missing pickup list.")?
                .iter()
                .any(|r| r["id"] == number);
            if pending != (payload["outcome"] == "Blocked") {
                return Ok(None);
            }
            json!({"card":number,"snapshot":task["snapshot"],"outcome":task["feedback"],"pending":pending})
        }
        "report" => {
            let q = source.read(Read::Request(number))?;
            let status = match s(payload, "op") {
                "ready" => "Ready to test",
                "blocked" => "In review",
                "claim" | "progress" => "In development",
                _ => bail!("Invalid request operation."),
            };
            if q["id"] != number
                || q["state"] != status
                || n(&q, "revision") != n(payload, "revision") + 1
            {
                return Ok(None);
            }
            if payload["op"] != "blocked" && q["worker"] != payload["worker"] {
                return Ok(None);
            }
            if payload["op"] == "ready" && q["commit"] != payload["commit"] {
                return Ok(None);
            }
            if payload["op"] != "claim" {
                let text = format!("{status} · {}", s(payload, "note"));
                if !q["discussion"].as_array().is_some_and(|list| {
                    list.iter()
                        .any(|c| c["author"] == actor && c["text"] == text)
                }) {
                    return Ok(None);
                }
            }
            fields(
                &q,
                &["id", "state", "revision", "worker", "commit", "edition"],
            )
        }
        "proposal" => {
            let result = source.read(Read::Tasks)?;
            let mut candidates = result["tasks"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|row| {
                    row["title"] == payload["title"]
                        && row["description"] == payload["description"]
                        && row["entry__key"] == payload["entry"]
                        && row["design__key"] == payload["design"]
                });
            let Some(row) = candidates.next() else {
                return Ok(None);
            };
            ensure!(
                candidates.next().is_none(),
                "Ambiguous writer request. Reconcile the Board manually."
            );
            fields(row, &["id", "updated"])
        }
        "sync" => {
            let v = source.read(Read::Writing(s(payload, "key").into()))?;
            if v["key"] != payload["key"]
                || hash(serde_json::to_vec(&v["source"])?) != s(payload, "textHash")
                || v["status"] != "Integrated"
            {
                return Ok(None);
            }
            fields(&v, &["key", "version", "status"])
        }
        _ => bail!("No such Connector delivery type."),
    };
    Ok(Some(proof))
}
impl Harness {
    fn verified_run(&self, p: &Value, run: &str) -> Result<Value> {
        self.write(|tx| verified(tx, p, run))
    }
    fn prepare_sync(&self, p: &Value, source: &dyn Source, a: &ConnectorAction) -> Result<Value> {
        let approved = self.verified_run(p, &a.run)?;
        let path = mapping(&a.key)?;
        let repo = Path::new(s(p, "root"));
        let baseline = integration::baseline(repo)?;
        ensure!(
            approved["commit"] == baseline.sha && !baseline.dirty.iter().any(|k| k == path),
            "Sync only the accepted commit, with the mapped game file unchanged."
        );
        let item = source.read(Read::Writing(a.key.clone()))?;
        let preview = source.read(Read::Preview(a.key.clone()))?;
        ensure!(
            preview["key"] == a.key
                && item["key"] == a.key
                && n(&item, "version") == a.version
                && item["status"] == "Approved"
                && item["approved"] == preview["text"],
            "The mapped text must match this exact writer-approved revision."
        );
        ensure!(
            item["source"] != preview["text"],
            "This writing is already in sync."
        );
        text_entry_for_sync(&preview["text"])?;
        Ok(
            json!({"key":a.key,"revision":a.version,"commit":approved["commit"],"textHash":hash(serde_json::to_vec(&preview["text"])?),"sourceHash":hash(serde_json::to_vec(&item["source"])?),"before":item["source"],"after":preview["text"]}),
        )
    }
    pub(super) fn preview_sync(
        &self,
        p: &Value,
        source: &dyn Source,
        a: &ConnectorAction,
    ) -> Result<Value> {
        let diff = self.prepare_sync(p, source, a)?;
        let digest = hash(serde_json::to_vec(&diff)?);
        let token = key(s(p, "id"), "preview", &format!("{}/{}", a.run, a.key));
        self.write(|tx|tx.put("syncPreviews",&json!({"id":token,"project":p["id"],"run":a.run,"digest":digest,"at":now(),"scope":p["connectorRevision"]})))?;
        Ok(json!({"diff":diff,"digest":digest}))
    }
    fn payload(
        &self,
        p: &Value,
        source: &dyn Source,
        a: &ConnectorAction,
        request: &str,
    ) -> Result<(&'static str, Value)> {
        let pid = s(p, "id");
        let worker = format!("harness-{}", &hash(request)[..18]);
        if a.op == "applySync" {
            let mut v = self.prepare_sync(p, source, a)?;
            let token = key(pid, "preview", &format!("{}/{}", a.run, a.key));
            let preview = self.write(|tx| tx.get("syncPreviews", &token))?;
            ensure!(
                preview["scope"] == p["connectorRevision"]
                    && preview["digest"] == hash(serde_json::to_vec(&v)?)
                    && preview["digest"] == a.item,
                "The preview changed. Review the scoped sync again."
            );
            v.as_object_mut().unwrap().remove("before");
            v.as_object_mut().unwrap().remove("after");
            return Ok(("sync", v));
        }
        if a.op == "sendProposal" {
            let draft = self.write(|tx| tx.get("writing", &a.item))?;
            ensure!(
                draft["project"] == pid
                    && draft["kind"] == "proposal"
                    && draft["status"] == "provisional"
                    && draft["key"] == a.key
                    && draft["summary"] == a.summary,
                "Choose a current, unsent writer proposal."
            );
            let mut v = json!({"title":format!("Writing proposal · {}",a.key),"description":format!("For writer review. Provisional text follows.\n\n{}",a.summary),"priority":"Normal"});
            let lane = if self
                .write(|tx| tx.find("connector", &key(pid, "writing", &a.key)))?
                .is_some()
            {
                "entry"
            } else {
                "design"
            };
            if lane == "design" {
                let d = source.read(Read::Design(a.key.clone()))?;
                ensure!(d["key"] == a.key, "Missing design link.");
            } else {
                let d = source.read(Read::Writing(a.key.clone()))?;
                ensure!(d["key"] == a.key, "Missing writing link.");
            }
            v[lane] = json!(a.key);
            return Ok(("proposal", v));
        }
        let row = self.write(|tx| tx.get("connector", &a.item))?;
        ensure!(
            row["project"] == pid && !yes(&row, "removed") && row["reference"] == a.key,
            "Review the current project item."
        );
        let number = a.key.parse::<i64>()?;
        if a.op == "feedback" {
            ensure!(
                row["lane"] == "board" && a.version == n(&row, "at"),
                "Review the current Board discussion."
            );
            validate_text(&a.summary, 1600)?;
            let data = verify_discussion(source, &row)?;
            ensure!(
                matches!(a.kind.as_str(), "Blocked" | "No game change" | "Integrated"),
                "Select a valid feedback outcome."
            );
            let mut v = json!({"op":"feedback","id":number,"snapshot":data["snapshot"],"worker":worker,"outcome":a.kind,"summary":a.summary.trim()});
            if a.kind == "Integrated" {
                validate_text(&a.location, 800)?;
                let proof = self.verified_run(p, &a.run)?;
                v["commit"] = proof["commit"].clone();
                v["where"] = json!(a.location.trim());
                v["tests"] = proof["summary"].clone();
            }
            return Ok(("feedback", v));
        }
        ensure!(
            row["lane"] == "queue"
                && matches!(a.op.as_str(), "claim" | "blocked" | "ready" | "progress"),
            "Queue reports are separate from the Board."
        );
        let ticket = source.read(Read::Request(number))?;
        ensure!(
            ticket["id"] == number
                && n(&ticket, "revision") == a.version
                && row["revision"] == a.version
                && row["key"] == ticket["key"],
            "Refresh the changed Queue revision."
        );
        ensure!(
            !yes(&ticket, "stale") || a.op == "blocked",
            "Stale design. Report a blocker."
        );
        let mut v = json!({"id":number,"revision":a.version,"op":a.op,"worker":worker});
        if a.op == "claim" {
            let design = source.read(Read::Design(s(&ticket, "key").into()))?;
            ensure!(
                ticket["state"] == "Queued"
                    && !s(&ticket, "reviewer").is_empty()
                    && ticket["edition"] == design["version"]
                    && !s(&ticket, "criteria").is_empty(),
                "A current, approved Queued request with criteria is required."
            );
            for reference in design["writing"].as_array().into_iter().flatten() {
                let k = s(reference, "key");
                if !k.starts_with("book/") {
                    let v = source.read(Read::Writing(k.into()))?;
                    ensure!(
                        v["version"] == reference["version"],
                        "Linked writing changed."
                    );
                }
            }
        } else {
            let owned = self
                .write(|tx| tx.find("claims", &key(pid, "queue", &a.key)))?
                .context("This session did not claim the request.")?;
            ensure!(
                owned["worker"] == ticket["worker"]
                    && ticket["state"] == "In development"
                    && owned["identity"] == p["connectorIdentity"],
                "Claim ownership changed."
            );
            validate_text(&a.summary, 3500)?;
            v["note"] = json!(a.summary.trim());
            v["worker"] = ticket["worker"].clone();
            if a.op == "ready" {
                v["commit"] = self.verified_run(p, &a.run)?["commit"].clone();
            }
        }
        Ok(("report", v))
    }
    pub(super) fn deliver(
        &self,
        p: &Value,
        source: &dyn Source,
        request: &str,
        a: &ConnectorAction,
    ) -> Result<Value> {
        let pid = s(p, "id");
        self.write(|tx| allow_delivery(tx, p, &a.run))?;
        let (channel, payload) = self.payload(p, source, a, request)?;
        let mut semantic = payload.clone();
        semantic.as_object_mut().unwrap().remove("worker");
        if channel == "feedback" && a.kind == "Blocked" {
            semantic.as_object_mut().unwrap().remove("snapshot");
        }
        let token = hash(serde_json::to_vec(&json!([pid, channel, semantic]))?);
        let prior=self.write(|tx|{
            allow_delivery(tx,p,&a.run)?;
            if let Some(old)=tx.find("effects",&token)?{return Ok(Some(old));}
            tx.put("effects",&json!({"id":token,"project":pid,"kind":"connector","channel":channel,"request":request,"run":a.run,"target":a.item,"reference":a.key,"identity":p["connectorIdentity"],"permission":p["permission"],"scope":p["connectorRevision"],"status":"sending","at":now()}))?;
            tx.put("connectorPrivate",&json!({"id":token,"project":pid,"payload":payload}))?;
            tx.audit(&json!({"project":pid,"run":a.run}),"Connector delivery",&format!("One {channel} request recorded for {}.",a.key))?;
            Ok(None)
        })?;
        if let Some(old) = prior {
            if old["status"] == "delivered" {
                return Ok(old);
            }
            return self.reconcile_connector(p, source, &token);
        }
        let write = match channel {
            "feedback" => Write::Feedback(payload.clone()),
            "proposal" => Write::Proposal(payload.clone()),
            "report" => Write::Report(payload.clone()),
            "sync" => Write::Sync(a.key.clone()),
            _ => bail!("Invalid delivery type."),
        };
        if channel != "proposal" || confirmed(source, channel, &payload)?.is_none() {
            if let Err(err) = self.write(|tx| allow_delivery(tx, p, &a.run)) {
                self.hold_delivery(
                    &token,
                    "Permissions changed before delivery. Nothing was sent.",
                )?;
                return Err(err);
            }
            let result = source.write(write);
            if let Err(error) = result {
                let message = if error.to_string().contains("conflict") {
                    "Revision conflict. Review current source before any new request."
                } else {
                    "Reply lost. Waiting for a destination receipt."
                };
                self.hold_delivery(&token, message)?;
            }
        }
        self.reconcile_connector(p, source, &token)
    }
    fn hold_delivery(&self, id: &str, message: &str) -> Result<()> {
        self.write(|tx| {
            let mut v = tx.get("effects", id)?;
            if v["status"] == "delivered" {
                return Ok(());
            }
            v["status"] = json!("hold");
            v["reason"] = json!(message);
            tx.put("effects", &v)
        })
    }
    pub(super) fn reconcile_connector(
        &self,
        p: &Value,
        source: &dyn Source,
        id: &str,
    ) -> Result<Value> {
        let pid = s(p, "id");
        let (effect, payload) = self.write(|tx| {
            let e = tx.get("effects", id)?;
            run_access(tx, p, s(&e, "run"), Operation::ConnectorRead)?;
            ensure!(
                e["kind"] == "connector" && e["project"] == pid && p["connectorIdentity"] == e["identity"],
                "Unrelated Connector delivery."
            );
            Ok((e, tx.get("connectorPrivate", id)?["payload"].clone()))
        })?;
        if effect["status"] == "delivered" {
            return Ok(effect);
        }
        let channel = s(&effect, "channel");
        let proof = match confirmed(source, channel, &payload) {
            Ok(Some(receipt)) => receipt,
            other => {
                self.hold_delivery(id,"No matching destination receipt. Inspect the current item. Nothing was resent.")?;
                return Err(other.err().unwrap_or_else(|| {
                    anyhow::anyhow!("Connector confirmation remains pending. No duplicate was sent.")
                }));
            }
        };
        self.write(|tx|{
            run_access(tx,p,s(&effect,"run"),Operation::ConnectorRead)?;
            let mut row=tx.get("effects",id)?;
            if row["status"]=="delivered"{return Ok(row);}
            row["status"]=json!("delivered");row["reason"]=Value::Null;row["confirmed"]=json!(now());tx.put("effects",&row)?;
            tx.put("receipts",&json!({"id":id,"kind":"connector","project":pid,"run":effect["run"],"channel":channel,"at":now(),"proof":proof}))?;
            if channel=="report"&&payload["op"]=="claim"{
                tx.put("claims",&json!({"id":key(pid,"queue",s(&effect,"reference")),"project":pid,"identity":p["connectorIdentity"],"worker":payload["worker"]}))?;
            }
            if channel=="proposal"{
                let mut draft=tx.get("writing",s(&effect,"target"))?;
                if draft["status"]=="provisional"{draft["status"]=json!("submitted");draft["card"]=proof["id"].clone();tx.put("writing",&draft)?;}
            }
            if channel=="sync"{
                let mut r=tx.get("runs",s(&effect,"run"))?;
                r["writing"]=json!("integrated");tx.put("runs",&r)?;
                if let Some(mut change)=tx.find("writing",s(&r,"writerChange"))?{change["status"]=json!("integrated");tx.put("writing",&change)?;}
            }
            tx.audit(&row,"Connector receipt",&format!("Confirmed {channel} on the destination."))?;
            Ok(row)
        })
    }
    pub(super) fn reconcile_pending(&self, p: &Value, source: &dyn Source) -> Result<()> {
        for e in self
            .write(|tx| tx.scoped("effects", s(p, "id"), None))?
            .into_iter()
            .filter(|e| {
                e["kind"] == "connector"
                    && matches!(s(e, "status"), "sending" | "hold")
                    && e["identity"] == p["connectorIdentity"]
            })
        {
            let _ = self.reconcile_connector(p, source, s(&e, "id"));
        }
        Ok(())
    }
}
fn text_entry_for_sync(v: &Value) -> Result<()> {
    ensure!(
        v.as_object().is_some_and(|m| m.len() == 3)
            && ["title", "note", "body"].iter().all(|k| v[*k]
                .as_str()
                .is_some_and(|txt| secrets::redact(txt) == txt)),
        "Unexpected writing fields in the candidate."
    );
    Ok(())
}

use super::*;

fn relevant(text: &str, value: &str) -> bool {
    !value.is_empty()
        && (text.contains(&value.to_lowercase())
            || value
                .split_whitespace()
                .filter(|word| word.len() > 4)
                .any(|word| text.contains(&word.to_lowercase())))
}
fn focused(row: &Value, text: &str) -> bool {
    let item = s(row, "reference");
    match s(row, "lane") {
        "board" => {
            text.contains(&format!("board #{item}"))
                || text.contains(&format!("board {item}"))
                || relevant(text, s(row, "title"))
        }
        "queue" => {
            text.contains(&format!("queue #{item}"))
                || text.contains(&format!("queue {item}"))
                || relevant(text, s(row, "key"))
        }
        _ => {
            relevant(text, item)
                || relevant(text, s(row, "title"))
                || relevant(text, s(row, "context"))
        }
    }
}
impl Harness {
    pub(crate) fn connector_before(&self, p: &Value, run: &Value, task: &Value) -> Result<()> {
        if !yes(p, "connector") {
            return Ok(());
        }
        let pid = s(p, "id");
        let rid = s(run, "id");
        self.write(|tx| require_reader(tx, p, task))?;
        let lock = self.project_gate(pid)?;
        let _g = lock
            .lock()
            .map_err(|_| anyhow::anyhow!("Connector operation interrupted."))?;
        let current = self.write(|tx| tx.get("runs", rid))?;
        if current["connectorChecked"] == run["revision"]
            && current["connectorRevision"] == p["connectorRevision"]
            && self.write(|tx| Ok(worker_sources(tx, p, task, &current)?.is_some()))?
        {
            return Ok(());
        }
        let bridge = Bridge::active(p)?;
        self.poll_connector(p, &bridge, now())?;
        self.connector_context(p, run, &bridge)
    }
    pub(super) fn connector_context(&self, p: &Value, run: &Value, source: &dyn Source) -> Result<()> {
        let pid = s(p, "id");
        let rid = s(run, "id");
        let text = format!("{} {}", s(run, "objective"), run["corrections"]).to_lowercase();
        let entries = self
            .write(|tx| tx.scoped("connector", pid, None))?
            .into_iter()
            .filter(|e| !yes(e, "removed"))
            .collect::<Vec<_>>();
        let mut wanted = BTreeSet::new();
        let mut cards = vec![];
        let mut references = vec![];
        for e in entries.iter().filter(|e| focused(e, &text)) {
            wanted.insert(s(e, "id").to_owned());
            if e["lane"] == "board" {
                if format!(" {text} ")
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '#')
                    .collect::<Vec<_>>()
                    .windows(2)
                    .any(|chunks| {
                        chunks[0] == "board"
                            && chunks[1].trim_start_matches('#') == s(e, "reference")
                    })
                {
                    cards.push(
                        json!({"id":e["id"],"reference":e["reference"],"snapshot":e["snapshot"]}),
                    );
                }
                for (field, kind) in [("entry__key", "writing"), ("design__key", "design")] {
                    if let Some(k) = e[field].as_str().filter(|v| !v.starts_with("book/")) {
                        wanted.insert(key(pid, kind, k));
                    }
                }
            }
            if e["lane"] == "queue" {
                wanted.insert(key(pid, "design", s(e, "key")));
            }
        }
        for e in entries.iter().filter(|e| e["lane"] == "queue") {
            if wanted.contains(&key(pid, "design", s(e, "key"))) {
                wanted.insert(s(e, "id").to_owned());
            }
        }
        if wanted.is_empty()
            && [
                "dialogue",
                "lore",
                "canon",
                "writing",
                "character",
                "realm",
                "guardian",
            ]
            .iter()
            .any(|w| text.contains(w))
        {
            for e in entries
                .iter()
                .filter(|v| {
                    v["lane"] == "writing" && matches!(s(v, "status"), "Approved" | "Integrated")
                })
                .take(10)
            {
                wanted.insert(s(e, "id").to_owned());
            }
        }
        let mut context = vec![];
        let mut revisions = vec![];
        for kind in ["board", "queue", "design", "writing"] {
            for e in entries.iter().filter(|e| e["lane"] == kind) {
                if !wanted.contains(s(e, "id")) {
                    continue;
                }
                ensure!(
                    context.len() < 36,
                    "Narrow the Connector references to one work batch."
                );
                let detail = self.detail(p, source, s(e, "id"))?;
                if kind == "design" {
                    for w in detail["writing"].as_array().into_iter().flatten() {
                        let k = s(w, "key");
                        if !k.starts_with("book/") {
                            wanted.insert(key(pid, "writing", k));
                        }
                    }
                }
                if matches!(kind, "writing" | "design") {
                    references.push(s(e, "reference").to_owned());
                }
                revisions.push(json!({"id":e["id"],"fingerprint":e["fingerprint"]}));
                context.push(json!({"area":kind,"reference":e["reference"],"data":detail}));
            }
        }
        ensure!(
            wanted.len() == context.len(),
            "A linked Connector entry is missing. Refresh or resolve the reference."
        );
        self.write(|tx| {
            available(tx, p, n(p, "permission"), Operation::ConnectorRead)?;
            let mut r = tx.get("runs", rid)?;
            ensure!(
                r["revision"] == run["revision"],
                "This plan changed during the Connector check."
            );
            r["connectorChecked"] = r["revision"].clone();
            r["connectorRevision"] = p["connectorRevision"].clone();
            r["connectorSources"] = json!(references);
            r["connectorCards"] = json!(cards);
            r["connectorInputs"] = json!(revisions);
            tx.put(
                "connectorContext",
                &json!({"id":rid,"project":pid,"revision":r["revision"],"connection":connection(p)?,"sources":context}),
            )?;
            tx.put("runs", &r)?;
            tx.audit(
                &r,
                "Connector references",
                &format!(
                    "Checked pending work and {} linked references. Private drafts excluded.",
                    context.len()
                ),
            )
        })
    }
    pub(crate) fn connector_validate(&self, p: &Value, run: &Value) -> Result<()> {
        self.connector_validate_with(p, run, &RunSource::default())
    }
    pub(crate) fn connector_validate_with(
        &self,
        p: &Value,
        run: &Value,
        adapter: &RunSource,
    ) -> Result<()> {
        if !yes(p, "connector") {
            ensure!(
                run["connectorChecked"].is_null() && run["writerChange"].is_null(),
                "Reconnect Connector to validate this writing."
            );
            return Ok(());
        }
        self.write(|tx| run_access(tx, p, s(run, "id"), Operation::ConnectorRead))?;
        adapter.with(p, |bridge| {
            self.poll_connector(p, bridge, now())?;
            if run["writerChange"].is_string() {
                self.check_writing(p, run, bridge)?;
            }
            Ok(())
        })?;
        self.write(|tx| {
            run_access(tx, p, s(run, "id"), Operation::ConnectorRead)?;
            let r = tx.get("runs", s(run, "id"))?;
            for rev in r["connectorInputs"].as_array().into_iter().flatten() {
                let current = tx.get("connector", s(rev, "id"))?;
                ensure!(
                    !yes(&current, "removed") && rev["fingerprint"] == current["fingerprint"],
                    "A linked Connector revision changed. Recheck the affected assignment."
                );
            }
            Ok(())
        })
    }
    pub(crate) fn connector_after(&self, p: &Value, rid: &str, adapter: &RunSource) -> Result<()> {
        if !yes(p, "connector") {
            return Ok(());
        }
        let r = self.write(|tx| {
            let run = tx.get("runs", rid)?;
            let sync = yes(p, "syncWriting") && run["writerChange"].is_string();
            let feedback = yes(p, "feedback")
                && run["connectorCards"]
                    .as_array()
                    .is_some_and(|cards| !cards.is_empty());
            if sync || feedback {
                allow_delivery(tx, p, rid)?;
            } else {
                run_access(tx, p, rid, Operation::ConnectorRead)?;
            }
            Ok(run)
        })?;
        adapter.with(p, |source| self.deliver_linked(p, &r, source))
    }

    fn deliver_linked(&self, p: &Value, r: &Value, source: &dyn Source) -> Result<()> {
        let pid = s(p, "id");
        let rid = s(r, "id");
        if yes(p, "syncWriting") && r["writerChange"].is_string() {
            let change = self.write(|tx| tx.get("writing", s(r, "writerChange")))?;
            let mut a = ConnectorAction {
                op: "previewSync".into(),
                key: s(&change, "key").into(),
                run: rid.into(),
                version: n(&change, "revision"),
                ..Default::default()
            };
            let diff = self.preview_sync(p, source, &a)?;
            a.op = "applySync".into();
            a.item = s(&diff, "digest").into();
            self.deliver(p, source, &key(pid, "accepted-sync", rid), &a)?;
        }
        if yes(p, "feedback") {
            for link in r["connectorCards"].as_array().into_iter().flatten() {
                let card = self.write(|tx| tx.get("connector", s(link, "id")))?;
                ensure!(
                    link["snapshot"] == card["snapshot"] && !yes(&card, "removed"),
                    "Board discussion changed. Review this feedback separately."
                );
                let decision = self
                    .write(|tx| {
                        Ok(tx
                            .scoped("decisions", pid, None)?
                            .into_iter()
                            .find(|d| d["run"] == rid && d["commit"] == r["commit"]))
                    })?
                    .context("Missing linked decision.")?;
                let note = format!(
                    "Implemented the reviewed change for Board #{} · {}. The linked commit passed the listed checks.",
                    s(&card, "reference"),
                    safe(s(&card, "title"), 180)
                );
                let context = plan::paths(&decision)
                    .into_iter()
                    .take(4)
                    .collect::<Vec<_>>()
                    .join(", ");
                let a = ConnectorAction {
                    op: "feedback".into(),
                    item: s(&card, "id").into(),
                    run: rid.into(),
                    key: s(&card, "reference").into(),
                    version: n(&card, "at"),
                    kind: "Integrated".into(),
                    summary: note,
                    location: context,
                    ..Default::default()
                };
                self.deliver(
                    p,
                    source,
                    &key(pid, "accepted-feedback", &format!("{rid}/{}", a.key)),
                    &a,
                )?;
            }
        }
        self.poll_connector(p, source, now())?;
        Ok(())
    }
    pub(super) fn project_gate(
        &self,
        project: &str,
    ) -> Result<std::sync::Arc<std::sync::Mutex<()>>> {
        let mut map = self
            .0
            .connector_locks
            .lock()
            .map_err(|_| anyhow::anyhow!("Connector session interrupted."))?;
        Ok(map.entry(project.to_string()).or_default().clone())
    }
}

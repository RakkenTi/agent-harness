//! Selected-chat references only. Project-linked sources, credentials,
//! prior assistant messages, prompts, command output and logs are excluded.
use super::*;
use rusqlite::OptionalExtension;

// An attempt completing is weaker evidence than a verified integration. Match
// the current task pointer and the exact revision. Never infer causality from
// two unrelated successes in the same chat or copy an outcome's free text.
fn recovery(tx: &Tx, r: &Request, failure: &Value) -> Result<Value> {
    let run = s(failure, "run");
    let Some(found) =
        tx.0.prepare_cached(
            "SELECT json_object('attempt',a.id,'at',json_extract(a.body,'$.at'),
            'local',json_extract(a.body,'$.localCollection'),
            'revision',json_extract(work.body,'$.revision'),
            'commit',json_extract(work.body,'$.commit'),
            'tree',json_extract(work.body,'$.testedTree'),
            'workspace',json_extract(work.body,'$.testedWorkspace'),
            'verified',json_extract(work.body,'$.technical')='verified'
                AND json_extract(work.body,'$.status')='completed')
        FROM records t
        JOIN records a ON a.collection='attempts' AND a.id=json_extract(t.body,'$.attempt')
        JOIN records work ON work.collection='runs' AND work.id=?4
        WHERE t.collection='tasks' AND t.id=?5
          AND work.project=?1 AND work.chat=?2 AND json_extract(work.body,'$.branch')=?3
          AND json_extract(work.body,'$.permission')=?8
          AND t.project=?1 AND t.chat=?2 AND json_extract(t.body,'$.branch')=?3
          AND json_extract(t.body,'$.run')=?4 AND json_extract(t.body,'$.role')=?6
          AND json_extract(t.body,'$.revision')=?7 AND json_extract(t.body,'$.status')='completed'
          AND json_extract(t.body,'$.connectorSource') IS NULL
          AND coalesce(json_extract(t.body,'$.sessionOrigins'),'[]')='[]'
          AND a.project=?1 AND a.chat=?2 AND json_extract(a.body,'$.branch')=?3
          AND json_extract(a.body,'$.run')=?4 AND json_extract(a.body,'$.task')=?5
          AND json_extract(a.body,'$.role')=?6 AND json_extract(a.body,'$.revision')=?7
          AND json_extract(a.body,'$.status')='completed'
          AND json_extract(a.body,'$.connectorSource') IS NULL
          AND coalesce(json_extract(a.body,'$.sessionOrigins'),'[]')='[]'
          AND coalesce(json_extract(a.body,'$.usagePermission'),?8)=?8
          AND a.rowid>(SELECT rowid FROM records WHERE collection='attempts' AND id=?9)",
        )?
        .query_row(
            params![
                r.project,
                r.chat,
                r.branch,
                run,
                s(failure, "task"),
                s(failure, "role"),
                n(failure, "revision"),
                r.permission,
                s(failure, "id")
            ],
            |row| row.get::<_, Value>(0),
        )
        .optional()?
    else {
        return Ok(Value::Null);
    };
    if !clean(s(&found, "attempt"), 100)
        || valid_id(s(&found, "attempt")).is_err()
        || n(failure, "at") <= 0
        || n(&found, "at") < n(failure, "at")
    {
        return Ok(Value::Null);
    }
    let mut result = json!({"attempt":found["attempt"],"at":found["at"],
        "local":n(&found,"local")==1,"status":"completed"});
    let revision = n(&found, "revision");
    if n(&found, "verified") != 1
        || revision < 1
        || !crate::integration::is_sha(s(&found, "commit"))
        || !crate::integration::is_sha(s(&found, "tree"))
        || !crate::broker::is_digest(s(&found, "workspace"))
    {
        return Ok(result);
    }
    let receipt = hash(format!("{run}/{revision}:integrate"));
    let proof=tx.0.prepare_cached(
        "SELECT e.id FROM records i JOIN records e ON e.collection='evidence'
         AND e.project=i.project AND e.chat=i.chat
         WHERE i.collection='receipts' AND i.id=?1 AND i.project=?2 AND i.chat=?3
           AND json_extract(i.body,'$.run')=?4 AND json_extract(i.body,'$.kind')='integration'
           AND json_extract(i.body,'$.commit')=?5 AND json_extract(i.body,'$.tree')=?6
           AND json_extract(i.body,'$.workspace')=?7
           AND json_extract(e.body,'$.run')=?4 AND json_extract(e.body,'$.revision')=?8
           AND json_extract(e.body,'$.tree')=?6 AND json_extract(e.body,'$.workspace')=?7
           AND json_extract(e.body,'$.kind')='workspace' AND json_extract(e.body,'$.status')='passed'
           AND json_extract(e.body,'$.accessible')=1
           AND json_extract(e.body,'$.connectorSource') IS NULL
           AND coalesce(json_extract(e.body,'$.sessionOrigins'),'[]')='[]'
         ORDER BY e.rowid DESC LIMIT 1"
    )?.query_row(params![receipt,r.project,r.chat,run,s(&found,"commit"),s(&found,"tree"),
        s(&found,"workspace"),revision],|row|row.get::<_,String>(0)).optional()?;
    if let Some(proof) = proof
        && valid_id(&proof).is_ok()
        && clean(&proof, 100)
    {
        result["status"] = json!("verified");
        result["commit"] = found["commit"].clone();
        result["revision"] = json!(revision);
        result["evidence"] = json!(proof);
        result["receipt"] = json!(receipt);
    }
    Ok(result)
}

fn issues(
    tx: &Tx,
    r: &Request,
    rows: &Rows,
    out: &mut Rows,
    records: Vec<Value>,
    partial: &mut bool,
) -> Result<()> {
    let mut groups = BTreeMap::<String, Vec<Value>>::new();
    for record in records {
        let key = json!([
            record["run"],
            record["task"],
            record["role"],
            record["revision"]
        ])
        .to_string();
        groups.entry(key).or_default().push(record);
    }
    for mut group in groups.into_values() {
        group.sort_by_key(|row| n(row, "at"));
        let latest = group.last().unwrap();
        let outcome = recovery(tx, r, latest)?;
        let digest = if group.len() == 1 && outcome.is_null() {
            // Preserve the old single-attempt digest, including dismissal.
            hash(latest.to_string())
        } else {
            hash(serde_json::to_vec(&(&group, &outcome))?)
        };
        let keys = group
            .iter()
            .map(|row| derived_id(&r.project, "failure", s(row, "id")))
            .collect::<Vec<_>>();
        // Keep the identity of owner-maintained legacy entries. Two separate
        // notes on older attempts must not silently overwrite one another.
        let mut anchors = keys
            .iter()
            .enumerate()
            .filter_map(|(i, key)| {
                rows.get(key)
                    .filter(|row| yes(row, "edited") || yes(row, "pinned") || yes(row, "hidden"))
                    .map(|_| i)
            })
            .collect::<Vec<_>>();
        if anchors.is_empty() {
            anchors.push(0);
        }
        for i in anchors {
            let record = &group[i];
            let title = format!("{} attempt · {}", s(record, "role"), s(record, "status"));
            let body = format!(
                "Task {}, revision {}. Check the attempt history before repeating this work.",
                s(record, "task"),
                n(record, "revision")
            );
            if !valid(&title, &body) {
                *partial = true;
                continue;
            }
            out.insert(keys[i].clone(),json!({"kind":"failure","origin":"failure","chat":r.chat,
                "branch":r.branch,"run":record["run"],"record":record["id"],"title":title,"body":body,
                "sourceDigest":digest,"history":{"count":group.len(),"task":record["task"],
                    "revision":record["revision"],"last":latest["id"],"outcome":outcome}}));
        }
    }
    Ok(())
}

pub(super) fn collect(
    tx: &Tx,
    r: &Request,
    rows: &Rows,
    out: &mut Rows,
    partial: &mut bool,
) -> Result<()> {
    if tx.find("chats", &r.chat)?.is_none() {
        return Ok(());
    }
    for (origin, kind) in [("decision", "decisions"), ("failure", "attempts")] {
        let mut failures = Vec::new();
        // Retain pinned or edited sources outside the recent window. Fetch
        // only the allowed fields, never an entire attempt or its logs.
        let keep = rows
            .values()
            .filter(|row| row["origin"] == origin && (yes(row, "pinned") || yes(row, "edited")))
            .map(|row| s(row, "record"))
            .collect::<Vec<_>>();
        let mut query = tx.0.prepare_cached(
            "SELECT json_object('id',id,'run',json_extract(body,'$.run'),
                'status',json_extract(body,'$.status'),'role',json_extract(body,'$.role'),
                'task',json_extract(body,'$.task'),'revision',json_extract(body,'$.revision'),
                'version',json_extract(body,'$.version'),'at',json_extract(body,'$.at'),
                'title',CASE WHEN ?1='decisions' THEN json_extract(body,'$.title') END,
                'requirement',CASE WHEN ?1='decisions' THEN json_extract(body,'$.requirement') END)
            FROM records WHERE collection=?1 AND project=?2 AND chat=?3
                AND json_extract(body,'$.connectorSource') IS NULL
                AND coalesce(json_extract(body,'$.sessionOrigins'),'[]')='[]'
                AND ((?1='decisions' AND json_extract(body,'$.status')='current'
                    AND coalesce(json_extract(body,'$.branch'),?4)=?4
                    AND coalesce(json_extract(body,'$.permission'),?7)=?7
                    AND json_extract(body,'$.side') IS NULL
                    AND coalesce(json_extract(body,'$.background'),0)=0
                    AND coalesce(json_extract(body,'$.sessionReads'),'[]')='[]'
                    AND json_extract(body,'$.source')='user')
                  OR (?1='attempts' AND json_extract(body,'$.branch')=?4
                    AND coalesce(json_extract(body,'$.usagePermission'),?7)=?7
                    AND json_extract(body,'$.status') IN ('blocked','failed')))
            ORDER BY id IN (SELECT value FROM json_each(?5)) DESC,rowid DESC LIMIT ?6",
        )?;
        let records = query.query_map(
            params![
                kind,
                r.project,
                r.chat,
                r.branch,
                json!(keep),
                keep.len() + if origin == "failure" { 32 } else { 8 },
                r.permission
            ],
            |row| row.get::<_, Value>(0),
        )?;
        for record in records {
            let record = record?;
            let key = s(&record, "id");
            let run = s(&record, "run");
            if valid_id(key).is_err() || (!run.is_empty() && valid_id(run).is_err()) {
                continue;
            }
            if !run.is_empty() {
                let allowed:bool=tx.0.query_row(
                    "SELECT EXISTS(SELECT 1 FROM records WHERE collection='runs' AND id=? AND project=? AND chat=?
                     AND json_extract(body,'$.branch')=? AND json_extract(body,'$.side') IS NULL
                     AND coalesce(json_extract(body,'$.permission'),?5)=?5
                     AND json_extract(body,'$.connectorSource') IS NULL
                     AND coalesce(json_extract(body,'$.sessionReads'),'[]')='[]'
                     AND coalesce(json_extract(body,'$.sessionOrigins'),'[]')='[]')",
                    params![run,r.project,r.chat,r.branch,r.permission],|row|row.get(0))?;
                if !allowed {
                    continue;
                }
            }
            if origin == "failure" {
                let role = s(&record, "role");
                let task = s(&record, "task");
                if !run.is_empty()
                    && valid_id(role).is_ok()
                    && valid_id(task).is_ok()
                    && clean(key, 100)
                    && clean(run, 100)
                    && n(&record, "revision") > 0
                {
                    failures.push(record);
                }
                continue;
            }
            let (title, body) = (
                s(&record, "title").to_owned(),
                s(&record, "requirement").to_owned(),
            );
            if !valid(&title, &body) {
                *partial = true;
                continue;
            }
            let mut item = json!({"kind":origin,"origin":origin,"chat":r.chat,"branch":r.branch,
                "record":key,"title":title,"body":body,"sourceDigest":hash(record.to_string())});
            if !run.is_empty() {
                item["run"] = json!(run);
            }
            out.insert(derived_id(&r.project, origin, key), item);
        }
        if !failures.is_empty() {
            issues(tx, r, rows, out, failures, partial)?;
        }
    }
    Ok(())
}

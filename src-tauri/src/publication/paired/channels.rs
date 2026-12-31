use super::*;

fn parse(text: &str, target: &str) -> Result<Value> {
    for line in text.lines().rev().take(200) {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let result = if entry["type"] == "result" {
            &entry["value"]
        } else {
            &entry
        };
        if result["channels"].is_array() {
            ensure!(
                result["target"] == target,
                "Butler reported a different destination."
            );
            return Ok(result["channels"].clone());
        }
    }
    bail!("Butler did not return a machine-readable channel report.")
}
pub(super) fn status(path: &Path, provider: &Provider) -> Result<Value> {
    ensure!(
        digest(path)? == provider.butler_digest,
        "Butler failed its integrity check."
    );
    let mut cmd = process::hidden(path);
    cmd.current_dir(path.parent().context("Missing Butler directory")?)
        .args(["status", provider.target.as_str(), "--json"]);
    let raw = process::output(&mut cmd, 50).map_err(|_| {
        anyhow::anyhow!(
            "Butler could not read the private project. Verify sign-in and connectivity."
        )
    })?;
    parse(&raw, &provider.target)
}
pub(super) fn existing(rows: &Value, channels: &[Vec<String>; 2]) -> Result<Value> {
    let all = rows.as_array().context("Missing channel list.")?;
    let mut targets = vec![];
    for aliases in channels {
        let matches = all
            .iter()
            .filter(|c| aliases.iter().any(|alias| alias == s(c, "name")))
            .collect::<Vec<_>>();
        ensure!(
            matches.len() == 1,
            "Each package needs exactly one existing channel. No channel was created."
        );
        let c = matches[0];
        ensure!(
            n(c, "uploadId") > 0
                && n(&c["head"], "id") > 0
                && c["head"]["state"] == "completed"
                && c["pending"].is_null(),
            "Wait for existing channel builds and inspect their status."
        );
        targets.push(json!({"name":c["name"],"uploadId":c["uploadId"],"head":c["head"]["id"]}));
    }
    ensure!(
        targets[0]["uploadId"] != targets[1]["uploadId"],
        "Both channels refer to the same upload."
    );
    Ok(json!(targets))
}
fn one<'a>(rows: &'a Value, bound: &Value, version: &str) -> Result<&'a Value> {
    let mut matches = rows
        .as_array()
        .context("Missing destination channels.")?
        .iter()
        .filter(|v| v["name"] == bound["name"]);
    let current = matches.next().context("An approved channel disappeared.")?;
    ensure!(
        matches.next().is_none() && current["uploadId"] == bound["uploadId"],
        "The destination upload or channel identity changed."
    );
    let head = &current["head"];
    ensure!(
        head["id"] == bound["head"] || head["userVersion"] == version,
        "Another build superseded this release."
    );
    ensure!(
        current["pending"].is_null() || current["pending"]["userVersion"] == version,
        "A different build is processing."
    );
    Ok(current)
}
pub(super) fn compare(rows: &Value, targets: &Value, version: &str) -> Result<()> {
    for i in 0..2 {
        one(rows, &targets[i], version)?;
    }
    Ok(())
}

pub(super) fn complete(rows: &Value, targets: &Value, version: &str) -> Result<Value> {
    let mut seen = vec![];
    for i in 0..2 {
        let c = one(rows, &targets[i], version)?;
        let head = &c["head"];
        ensure!(
            c["pending"].is_null()
                && head["state"] == "completed"
                && head["userVersion"] == version
                && n(head, "id") > 0
                && head["id"] != targets[i]["head"],
            "The {} channel has not finished processing. Check its receipt again.",
            s(c, "name")
        );
        seen.push(json!({"channel":c["name"],"upload":c["uploadId"],"build":head["id"],"version":version,"status":"completed"}));
    }
    Ok(json!(seen))
}
pub(super) fn deliver(
    h: &Harness,
    r: &check::Ready,
    bound: &Value,
    path: &Path,
    version: &str,
    expected: &Value,
) -> Result<()> {
    let provider = approved(&r.project, &r.bound["adapter"])?;
    let (butler, _, _) = tools(h, &r.project, &provider)?;
    let channel = s(bound, "name");
    let target = format!("{}:{channel}", provider.target);
    let rows = status(&butler, &provider)?;
    let current = one(&rows, bound, version)?;
    let prior =
        current["head"]["userVersion"] == version || current["pending"]["userVersion"] == version;
    let key = hash(format!("{}/{target}/{version}", s(&r.row, "id")));
    let fingerprint = digest(path)?;
    ensure!(
        expected.as_str() == Some(fingerprint.as_str()),
        "The approved archive changed."
    );
    check::unchanged(h, r)?;
    let send=h.write(|tx|{
        check::live(tx,r)?;
        if let Some(existing)=tx.find("effects",&key)?{
            ensure!(existing["release"]==r.row["id"]&&existing["target"]==target&&existing["digest"]==fingerprint&&existing["version"]==version,"Different upload is already recorded.");
            ensure!(prior,"The {channel} upload has no confirmed outcome. Reconcile with the destination before any new upload.");
            return Ok(false);
        }
        ensure!(!prior&&current["pending"].is_null()&&current["head"]["state"]=="completed","A different release may already use this timestamp.");
        tx.put("effects",&json!({"id":key,"kind":"upload","project":r.project["id"],"release":r.row["id"],"version":version,"target":target,"digest":fingerprint,"status":"sending","at":now()}))?;
        Ok(true)
    })?;
    if send {
        ensure!(
            digest(&butler)? == provider.butler_digest,
            "Butler failed its integrity check."
        );
        let mut cmd = process::hidden(&butler);
        cmd.current_dir(butler.parent().context("Missing Butler directory.")?)
            .arg("push")
            .arg(process::display(path))
            .arg(&target)
            .args(["--userversion", version, "--json"]);
        let _ = process::output(&mut cmd, 3600);
    }
    let verified = status(&butler, &provider)?;
    let latest = one(&verified, bound, version)?;
    let visible = latest["head"]["userVersion"] == version;
    let active = latest["pending"]["userVersion"] == version;
    h.write(|tx| {
        let mut item = tx.get("effects", &key)?;
        item["status"] = json!(if visible && latest["head"]["state"] == "completed" {
            "delivered"
        } else if active {
            "processing"
        } else {
            "hold"
        });
        item["checkedAt"] = json!(now());
        tx.put("effects", &item)
    })?;
    ensure!(
        visible || active,
        "The {channel} upload outcome is uncertain. Check the destination. No repeat upload will be attempted."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paired_channels_require_actual_completion_and_exact_identities() -> Result<()> {
        let version = "20261228-191111";
        let target = "demo/pair";
        let aliases = [
            vec!["windows".into()],
            vec!["linux".into(), "linux-x86_64".into()],
        ];
        let old = json!([{"name":"windows","uploadId":10,"head":{"id":31,"state":"completed"}},{"name":"linux-x86_64","uploadId":11,"head":{"id":12,"state":"completed"}}]);
        let reply = json!({"type":"result","value":{"target":target,"channels":old}});
        let rows = parse(&format!("progress\n{reply}\n"), target)?;
        let bound = existing(&rows, &aliases)?;
        let mut ambiguous = old.clone();
        ambiguous
            .as_array_mut()
            .unwrap()
            .push(json!({"name":"linux"}));
        assert!(existing(&ambiguous, &aliases).is_err());
        let mut duplicate = old.clone();
        duplicate[1]["uploadId"] = duplicate[0]["uploadId"].clone();
        assert!(existing(&duplicate, &aliases).is_err());
        assert!(complete(&old, &bound, version).is_err());
        let mut changed = old.clone();
        changed[0]["head"] = json!({"id":34,"userVersion":version,"state":"completed"});
        changed[1]["pending"] = json!({"id":19,"userVersion":version,"state":"started"});
        compare(&changed, &bound, version)?;
        assert!(complete(&changed, &bound, version).is_err());
        changed[1]["pending"] = Value::Null;
        changed[1]["head"] = json!({"id":19,"userVersion":version,"state":"completed"});
        assert_eq!(complete(&changed, &bound, version)?[1]["build"], 19);
        changed[0]["uploadId"] = json!(55);
        assert!(compare(&changed, &bound, version).is_err());
        assert!(parse(r#"{"channels":[],"target":"another/game"}"#, target).is_err());
        changed[1]["name"] = json!("another");
        assert!(existing(&changed, &aliases).is_err());
        Ok(())
    }
}

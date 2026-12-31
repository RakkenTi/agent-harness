//! The remote work scope is an alias, never a filesystem path. A desktop
//! selection, short-lived review and fresh server reservation are independent.
use super::*;
use crate::store::{hash, id, s};
#[path = "sync_file.rs"]
mod file;
use file::Access;
#[path = "sync_batch.rs"]
mod batch;
#[cfg(test)]
#[path = "sync_tests.rs"]
pub(super) mod tests;

const LIMIT: usize = 16384;
const INVALID: &str = "Invalid Hub transfer. Sync and review the offer again.";
const STALE: &str = "The review expired or the selection changed. Review both versions again.";
const CONFLICT: &str = "Local changes conflict with this transfer. Keep the local file and reconcile the differences first.";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Selection {
    project: String,
    path: String,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Action {
    Batch {
        request: batch::Command,
    },
    Base {
        file: Selection,
    },
    Share {
        file: Selection,
        work: String,
        fence: u64,
        target: String,
        base: String,
        proof: Option<String>,
    },
    Receive {
        file: Selection,
        id: String,
        proof: Option<String>,
    },
    Backup {
        file: Selection,
        id: String,
    },
    Resolve {
        id: String,
        status: String,
    },
}

pub(super) fn safe_text(text:&str,token:&str,root:&Path,profile:&Path)->Result<()> {
    file::content(text,token)?;
    file::sharable(text,root,profile)
}

fn sha(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn metadata(v: &Value) -> Result<Value> {
    let mut out = pick(
        v,
        "id work fence source target project expires status leaseUntil now",
    );
    ensure!(
        ["id", "work", "source", "target"]
            .iter()
            .all(|k| key(s(v, k)))
            && v["source"] != v["target"]
            && v["fence"].as_u64().is_some_and(|f| f > 0)
            && v["resources"] == json!([])
            && v["expires"].is_u64()
            && matches!(
                s(v, "status"),
                "offered"
                    | "reserved"
                    | "applied"
                    | "restored"
                    | "declined"
                    | "conflict"
                    | "recovery"
                    | "expired"
            ),
        INVALID
    );
    let scope: Reservation =
        serde_json::from_value(json!({"project":v["project"],"resources":[]}))?;
    scope.stamp()?;
    let files = v["files"].as_array().context(INVALID)?;
    if files.first().is_some_and(|f| f.get("bytes").is_some()) {
        out["files"] = batch::manifest(files)?;
        return Ok(out);
    }
    ensure!(files.len() == 1, INVALID);
    let f = &files[0];
    file::path(s(f, "path"))?;
    ensure!(
        sha(s(f, "baseSha256")) && sha(s(f, "sha256")) && f["baseSha256"] != f["sha256"],
        INVALID
    );
    out["files"] = json!([pick(f, "path baseSha256 sha256")]);
    Ok(out)
}

pub(super) fn snapshot(response: &Value) -> Result<Value> {
    let mut visible = Vec::new();
    for row in response["transfers"].as_array().context(INVALID)? {
        if (row["target"] == response["self"]["id"] || row["source"] == response["self"]["id"])
            && let Ok(clean) = metadata(row)
        {
            visible.push(clean);
        }
    }
    Ok(Value::Array(visible))
}

struct Remote {
    base: String,
    digest: String,
    text: String,
}
fn incoming(row: &Value, a: &Account, transfer: &str, path: &str) -> Result<Remote> {
    let meta = metadata(row)?;
    ensure!(
        meta["id"] == transfer
            && meta["target"] == a.id
            && meta["files"][0]["path"] == path
            && matches!(s(row, "status"), "offered" | "reserved"),
        INVALID
    );
    let f = &row["files"][0];
    let text = s(f, "text");
    file::content(text, &a.token)?;
    let digest = hash(text);
    ensure!(f["sha256"] == digest, INVALID);
    Ok(Remote {
        base: s(f, "baseSha256").to_owned(),
        digest,
        text: text.to_owned(),
    })
}

// Bind one GUI confirmation to a digest only. No project text in global state.
pub(super) struct Review {
    proof: String,
    identity: String,
    started: Deadline,
}
static LAST: Mutex<Option<Review>> = Mutex::new(None);
pub(super) fn approval(
    slot: &Mutex<Option<Review>>,
    proof: Option<String>,
    identity: String,
) -> Result<Option<String>> {
    let mut held = slot.lock().map_err(|_| anyhow::anyhow!(STALE))?;
    if let Some(proof) = proof {
        let prior = held.take().context(STALE)?;
        ensure!(
            prior.identity == identity
                && prior.proof == proof
                && !prior.started.remaining().is_zero(),
            STALE
        );
        Ok(None)
    } else {
        let proof = id();
        *held = Some(Review {
            proof: proof.clone(),
            identity,
            started: Deadline::start(),
        });
        Ok(Some(proof))
    }
}

fn editing(v: &Value) -> bool {
    v["role"] == "worker"
        && v["writeProtocol"] == 1
        && v["capabilities"]
            .as_array()
            .is_some_and(|l| l.iter().any(|c| c == "edit"))
}
fn outbound<'a>(
    state: &'a Value,
    account: &Account,
    work: &str,
    fence: u64,
    target: &str,
) -> Result<&'a Value> {
    let row = state["work"]
        .as_array()
        .context(INVALID)?
        .iter()
        .find(|r| r["id"] == work)
        .context(INVALID)?;
    ensure!(
        key(work)
            && key(target)
            && fence > 0
            && target != account.id
            && state["devices"]
                .as_array()
                .is_some_and(|d| d.iter().any(|r| r["id"] == target && editing(r)))
            && row["owner"] == account.id
            && row["fence"] == fence
            && row["access"] == "write"
            && row["resources"] == json!([])
            && row["needsRecovery"] == 0
            && row["transferOpen"] == 1
            && matches!(s(row, "status"), "review" | "complete")
            && Reservation::read(row)?.is_some(),
        "Select a finished exclusive write assignment and a different paired editing device."
    );
    Ok(row)
}

fn guarded(row: &Value, started: Deadline) -> Result<()> {
    let until = row["leaseUntil"].as_u64().context(INVALID)?;
    let now = row["now"].as_u64().context(INVALID)?;
    let remaining = Duration::from_millis(until.saturating_sub(now));
    ensure!(
        row["status"] == "reserved"
            && remaining <= Duration::from_secs(120)
            && remaining > WINDOW.saturating_sub(started.remaining()) + Duration::from_secs(15)
            && !started.remaining().is_zero(),
        "The file reservation expired. Keep the local copy and check recovery."
    );
    Ok(())
}

fn process(
    h: &crate::Harness,
    a: &Account,
    action: Action,
    client: &impl Client,
    slot: &Mutex<Option<Review>>,
) -> Result<Value> {
    let root = h.profile();
    let url = endpoint(&a.origin, a.tunnel)?;
    let post = |op: &str, payload: Value| client.post(&url, op, Some(&a.token), &payload);
    let transfer = |payload: Value| post("transfer", payload);
    let state = || -> Result<Value> {
        let v = post("state", json!({}))?;
        ensure!(
            v["transferProtocol"] == 1
                && v["writeProtocol"] == 1
                && v["self"]["id"] == a.id
                && editing(&v["self"]),
            "Sync with a paired, edit-enabled device first."
        );
        Ok(v)
    };
    let resolve = |id: &str, status: &str| -> Result<Value> {
        ensure!(key(id), INVALID);
        let row = transfer(json!({"kind":"resolve","id":id,"status":status}))?;
        ensure!(
            row["status"] == status && row["id"] == id && row["target"] == a.id,
            INVALID
        );
        Ok(json!({"status":status}))
    };
    match action {
        Action::Batch { request } => batch::run(h, a, request, slot, state, transfer),
        Action::Base { file } => h.write(|tx| {
            let f = file::select(tx, a, &file, Access::Inspect)?;
            Ok(json!({"sha256":hash(f.text)}))
        }),
        Action::Backup { file, id } => h.write(|tx| {
            let f = file::select(tx, a, &file, Access::Recovery)?;
            file::restore_preview(root, &id, &f, &a.token)
        }),
        Action::Resolve { id, status } => {
            ensure!(matches!(status.as_str(), "declined" | "conflict"), INVALID);
            resolve(&id, &status)
        }
        Action::Share {
            file,
            work,
            fence,
            target,
            base,
            proof,
        } => {
            ensure!(
                sha(&base),
                "Capture the common base before editing, or enter the recipient's exact original SHA-256."
            );
            let v = state()?;
            let row = outbound(&v, a, &work, fence, &target)?;
            let alias = s(row, "project");
            let selected = h.write(|tx| file::select(tx, a, &file, Access::Share))?;
            let digest = hash(&selected.text);
            ensure!(
                digest != base,
                "The selected file has not changed from the common base."
            );
            let request = hash(serde_json::to_vec(&(
                &a.id, &work, fence, &target, alias, &file.path, &base, &digest,
            ))?);
            let binding = hash(serde_json::to_vec(&(&a.token, &selected.scope, &request))?);
            if let Some(proof) = approval(slot, proof, binding)? {
                return Ok(
                    json!({"proof":proof,"after":selected.text,"project":alias,"digest":digest,"base":base}),
                );
            }
            let payload = json!({"kind":"send","requestId":request,"work":work,"fence":fence,"target":target,
                "files":[{"path":file.path,"baseSha256":base,"sha256":digest,"text":selected.text}]});
            drop(selected);
            let response = transfer(payload)?;
            let sent = metadata(&response)?;
            ensure!(
                sent["source"] == a.id
                    && sent["target"] == target
                    && sent["work"] == work
                    && sent["fence"] == fence
                    && sent["project"] == alias
                    && sent["files"][0]["path"] == file.path
                    && sent["files"][0]["baseSha256"] == base
                    && sent["files"][0]["sha256"] == digest,
                INVALID
            );
            Ok(json!({"status":sent["status"],"id":sent["id"]}))
        }
        Action::Receive { file, id, proof } => {
            ensure!(key(&id), INVALID);
            file::path(&file.path)?;
            let row = transfer(json!({"kind":"fetch","id":id,"preview":1}))?;
            let remote = incoming(&row, a, &id, &file.path)?;
            let mode = if proof.is_some() {
                Access::Apply
            } else {
                Access::Inspect
            };
            let selected = h.write(|tx| file::select(tx, a, &file, mode))?;
            let current = hash(&selected.text);
            let already =
                current == remote.digest && file::reconciles(root, &id, &selected, &remote);
            let conflict = current != remote.base && !already;
            let identity = |f: &file::Selected| -> Result<String> {
                Ok(hash(serde_json::to_vec(&(
                    &a.token,
                    &f.scope,
                    hash(&f.text),
                    &id,
                    &row["work"],
                    &row["source"],
                    &row["fence"],
                    &row["project"],
                    &remote.base,
                    &remote.digest,
                ))?))
            };
            let reviewed = identity(&selected)?;
            if let Some(proof) = approval(slot, proof, reviewed.clone())? {
                return Ok(
                    json!({"proof":proof,"before":selected.text,"after":remote.text,"project":row["project"],
                    "source":row["source"],"base":remote.base,"digest":remote.digest,"current":current,
                    "conflict":conflict,"already":already}),
                );
            }
            ensure!(!conflict, CONFLICT);
            drop(selected);
            let fresh = state()?;
            ensure!(
                row["status"] == "reserved"
                    || (fresh["self"]["status"] == "idle"
                        && fresh["self"]["available"].as_u64().is_some_and(|n| n > 0)),
                "Set this device idle with an available slot before applying."
            );
            let started = Deadline::start();
            let lease = transfer(json!({"kind":"fetch","id":id}))?;
            let confirmed = incoming(&lease, a, &id, &file.path)?;
            ensure!(
                remote.digest == confirmed.digest
                    && remote.base == confirmed.base
                    && ["project", "work", "fence", "source"]
                        .iter()
                        .all(|k| row[*k] == lease[*k]),
                STALE
            );
            guarded(&lease, started)?;
            h.write(|tx| {
                let mut selected = file::select(tx, a, &file, Access::Apply)?;
                ensure!(identity(&selected)? == reviewed, CONFLICT);
                file::install(root, &id, &mut selected, &remote, || {
                    guarded(&lease, started)
                })
            })?;
            resolve(&id,"applied").context("Local file verified. Sync before retrying the receipt. Do not overwrite later edits.")
        }
    }
}

pub(super) fn run(h: &crate::Harness, action: Action) -> Result<Value> {
    let _operation = h.operating(true)?;
    let _gate = GATE.lock().map_err(|_| anyhow::anyhow!(INVALID))?;
    let root = h.profile();
    ensure!(
        supervisor::status(root) == json!([]),
        "Finish supervised work before transferring files."
    );
    let a = Native.load(root)?.context("Pair this computer first.")?;
    a.validate()?;
    let mut result = process(h, &a, action, &Native, &LAST)?;
    safe_output(&mut result, &a.token);
    Ok(result)
}

//! On-demand checks for stored packages. No extraction or process launch.
use super::*;

/// An update must preserve access to both installed and rollback packages.
/// Inspect one row at a time in the frozen profile. Never launch a tool,
/// replace an extension or change consent during desktop maintenance.
#[cfg(windows)]
pub(crate) fn verify_update_profile(db: &Connection) -> Result<()> {
    if !exists(db)? {
        return Ok(());
    }
    let mut query =
        db.prepare("SELECT id,manifest,signer,state,package,previous FROM offline_extensions")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let manifest: Manifest = serde_json::from_str(row.get_ref(1)?.as_str()?)?;
        let signer = row.get_ref(2)?.as_str()?;
        let state: State = serde_json::from_str(row.get_ref(3)?.as_str()?)?;
        ensure!(row.get_ref(0)?.as_str()? == manifest.id);
        ensure!(status(row.get_ref(4)?.as_blob()?, signer, &manifest, None) == "verified");
        match (
            state.previous.as_deref(),
            row.get_ref(5)?.as_blob_or_null()?,
        ) {
            (None, None) => {}
            (Some(version), Some(bytes)) => {
                ensure!(status(bytes, signer, &manifest, Some(version)) == "verified");
            }
            _ => bail!("The previous extension receipt is incomplete."),
        }
    }
    Ok(())
}

fn status(raw: &[u8], signer: &str, manifest: &Manifest, previous: Option<&str>) -> &'static str {
    let Ok(package) = Package::inspect(raw) else {
        return "invalid";
    };
    if package.signer != signer || package.manifest.id != manifest.id {
        return "invalid";
    }
    let matches = match previous {
        Some(version) => package.manifest.version == version,
        None => &package.manifest == manifest,
    };
    if !matches {
        "invalid"
    } else if !package.compatible() {
        "incompatible"
    } else {
        "verified"
    }
}

pub(super) fn require_current(
    host: &impl Host,
    r: &Request,
    manifest: &Manifest,
    signer: &str,
) -> Result<()> {
    let raw: Vec<u8> = host.with(r, |db| {
        load(db, r)?;
        Ok(db.query_row(
            "SELECT package FROM offline_extensions WHERE project=? AND id=?",
            params![r.project, r.id],
            |row| row.get(0),
        )?)
    })?;
    ensure!(
        status(&raw, signer, manifest, None) == "verified",
        "The installed package is invalid or incompatible. Check package health before enabling access."
    );
    Ok(())
}

pub(super) fn check(host: &impl Host, r: &Request) -> Result<Value> {
    let ((manifest, state, signer), raw, backup) = host.with(r, |db| {
        let current = load(db, r)?;
        let (raw, backup): (Vec<u8>, Option<Vec<u8>>) = db.query_row(
            "SELECT package, previous FROM offline_extensions WHERE project=? AND id=?",
            params![r.project, r.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok((current, raw, backup))
    })?;
    // Verify outside the database transaction and discard the result if
    // this installation or its project permissions changed meanwhile.
    let current = status(&raw, &signer, &manifest, None);
    let rollback = match (backup, state.previous.as_deref()) {
        (None, None) => "none",
        (None, Some(_)) => "missing",
        (Some(_), None) => "invalid",
        (Some(bytes), Some(version)) => status(&bytes, &signer, &manifest, Some(version)),
    };
    host.with(r, |db| {
        load(db, r)?;
        let mut view = list(db, &r.project)?;
        view["health"] = json!({"id":r.id,"digest":r.digest,"current":current,
            "rollback":rollback,"api":manifest.api,"platform":manifest.platform});
        Ok(view)
    })
}

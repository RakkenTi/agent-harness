//! Installer-only verifier. No installation paths, network, process launches,
//! key provisioning or private key material. The pinned setup supplies stdin.
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use serde_json::Value;
use std::io::Read;

fn stable(text: &str) -> Option<Version> {
    let v = Version::parse(text).ok()?;
    (v.pre.is_empty()
        && v.build.is_empty()
        && v.major.max(v.minor).max(v.patch) <= u16::MAX.into())
    .then_some(v)
}

fn same_series_release(catalog: &Value, version: &str) -> Option<()> {
    let release = &catalog["release"];
    // The public product requires an explicit series and never adopts a bridge receipt.
    (catalog["series"].as_u64() == Some(1)
        && release["transition"].is_null()
        && release["version"] == version
        && stable(version)? > stable(release["minimum"].as_str()?)?)
    .then_some(())
}

fn verify(data: &str) -> Option<()> {
    let mut parts = data.lines();
    let key =
        VerifyingKey::from_bytes(&STANDARD.decode(parts.next()?).ok()?.try_into().ok()?).ok()?;
    let hash = parts.next()?.to_ascii_lowercase();
    let size = parts.next()?.parse::<u64>().ok()?;
    let version = parts.next()?;
    let channel = parts.next()?;
    let at = parts.next()?.parse::<i64>().ok()?;
    let bytes = STANDARD.decode(parts.next()?).ok()?;
    if parts.next().is_some()
        || bytes.len() > 1024 * 1024
        || hash.len() != 64
        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
        || !(1..=2147483648).contains(&size)
    {
        return None;
    }
    let doc: Value = serde_json::from_slice(&bytes).ok()?;
    let sig = Signature::from_slice(&STANDARD.decode(doc["signature"].as_str()?).ok()?).ok()?;
    let catalog = doc.get("catalog")?;
    key.verify_strict(&serde_json::to_vec(catalog).ok()?, &sig)
        .ok()?;
    same_series_release(catalog, version)?;
    let release = &catalog["release"];
    let artifact = &release["artifact"];
    let issued = catalog["issued"].as_i64()?;
    let expires = catalog["expires"].as_i64()?;
    // A receipt authorizes only already-installed bytes. The download window
    // may have closed since the healthy update. Never fetch or install here.
    (catalog["product"] == "dev.agentharness.universal"
        && catalog["platform"] == "windows"
        && catalog["arch"] == "x86_64"
        && catalog["sequence"].as_i64()? > 0
        && issued > 0
        && expires > issued
        && expires - issued <= 31 * 86_400_000
        && issued <= at.saturating_add(60_000)
        && matches!(channel, "stable" | "experimental")
        && catalog
            .get("channel")
            .map_or(channel == "stable", |v| v == channel)
        && release["protocol"] == 1
        && release["schema"] == 1
        && release.get("plugin_api").is_none_or(|v| v == 1)
        && artifact["sha256"] == hash
        && artifact["size"] == size
        && artifact["file"].as_str()?.ends_with(".exe"))
    .then_some(())
}

fn main() {
    let mut input = String::new();
    if std::io::stdin()
        .take(2_097_153)
        .read_to_string(&mut input)
        .is_err()
        || input.len() > 2_097_152
        || verify(&input).is_none()
    {
        std::process::exit(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn legacy_receipts_cannot_adopt_other_series_or_transitions() {
        let mut doc = json!({"release":{"version":"1.0.11","minimum":"1.0.7"}});
        assert!(same_series_release(&doc, "1.0.11").is_none());
        for series in [json!(0), json!(2), json!(-1), json!("0"), Value::Null] {
            doc["series"] = series;
            assert!(same_series_release(&doc, "1.0.11").is_none());
        }
        doc["series"] = json!(1);
        assert!(same_series_release(&doc, "1.0.11").is_some());
        doc["release"]["transition"] = json!({"series":1});
        assert!(same_series_release(&doc, "1.0.11").is_none());
    }

    #[test]
    fn numeric_comparison_matches_the_windows_installer_range() {
        let mut doc = json!({"series":1,"release":{"minimum":"1.0.7"}});
        for version in ["1.0.7", "1.0.0", "1.0.08", "1.0.8+trial", "1.0.8-rc1", "1.0.65536"] {
            doc["release"]["version"] = json!(version);
            assert!(same_series_release(&doc, version).is_none(), "{version}");
        }
        doc["release"]["version"] = json!("1.0.65535");
        assert!(same_series_release(&doc, "1.0.65535").is_some());
        assert!(same_series_release(&doc, "1.0.8").is_none());
    }
}

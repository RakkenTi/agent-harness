use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};

const BAD: &str = "Invalid signed extension. Check the package, system and publisher.";
const FILE_LIMIT: usize = 12 * 1024 * 1024;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Envelope {
    public_key: String,
    signature: String,
    manifest: String,
    server: String,
}

pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub(super) fn key(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(super) struct Package {
    pub manifest: Manifest,
    pub signer: String,
    pub binary: Vec<u8>,
}
impl Package {
    pub fn read(raw: &[u8]) -> Result<Self> {
        let pkg = Self::inspect(raw)?;
        ensure!(
            pkg.compatible(),
            "This extension requires a different platform or extension API."
        );
        Ok(pkg)
    }
    pub(super) fn compatible(&self) -> bool {
        self.manifest.api == 1
            && (self.manifest.tools.is_empty()
                || self.manifest.platform
                    == format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH))
    }
    // A verified foreign manifest may be compared, never installed or run.
    pub(super) fn inspect(raw: &[u8]) -> Result<Self> {
        ensure!(raw.len() <= FILE_LIMIT, BAD);
        let f: Envelope = serde_json::from_slice(raw).context(BAD)?;
        let read = |v: &str| STANDARD.decode(v).context(BAD);
        let encoded = read(&f.manifest)?;
        ensure!(encoded.len() <= 16384, BAD);
        let public = read(&f.public_key)?;
        let verifier =
            VerifyingKey::from_bytes(public.as_slice().try_into().context(BAD)?).context(BAD)?;
        let sig = Signature::from_slice(&read(&f.signature)?).context(BAD)?;
        verifier.verify_strict(&encoded, &sig).context(BAD)?;
        let manifest: Manifest = serde_json::from_slice(&encoded).context(BAD)?;
        let label = |s: &str, n| usable(s, n) && s.chars().all(|c| !c.is_control());
        ensure!(key(&manifest.platform), BAD);
        ensure!(
            key(&manifest.id)
                && label(&manifest.name, 80)
                && label(&manifest.description, 500)
                && (usable(&manifest.skill, 2048)
                    || (manifest.skill.is_empty() && !manifest.entries.is_empty())),
            BAD
        );
        ensure!(
            semver::Version::parse(&manifest.version).is_ok() && manifest.version.len() <= 48,
            BAD
        );
        let mut ids = BTreeSet::new();
        ensure!(
            manifest.tools.len() <= 16
                && manifest.tools.iter().all(|t| key(&t.id)
                    && t.valid_inputs()
                    && label(&t.name, 80)
                    && ids.insert(t.id.as_str())
                    && t.panel.as_ref().is_none_or(|p| t.review_app && p.valid())),
            BAD
        );
        ensure!(manifest.entries.len() <= 12, BAD);
        for entry in &manifest.entries {
            ensure!(key(&entry.id) && ids.insert(entry.id.as_str()), BAD);
            let view = entry.describe().context(BAD)?;
            let variables = view["variables"].as_array().context(BAD)?;
            for (name, choices) in &entry.choices {
                let mut seen = BTreeSet::new();
                ensure!(
                    variables.iter().any(|v| v.as_str() == Some(name.as_str()))
                        && (1..=8).contains(&choices.len())
                        && choices.iter().all(|v| label(v, 80)
                            && v.trim() == v
                            && seen.insert(v.to_lowercase())
                            && crate::secrets::inspect(v.as_bytes()).is_ok()),
                    BAD
                );
            }
        }
        contributions::validate_links(&manifest)?;
        let binary = read(&f.server)?;
        ensure!(
            binary.len() <= 8 * 1024 * 1024 && digest(&binary) == manifest.sha256,
            BAD
        );
        if manifest.tools.is_empty() {
            // A portable, text-only package still signs the digest of the empty
            // server. Never accept an executable under the portable platform.
            ensure!(
                manifest.platform == "any" && !manifest.entries.is_empty() && binary.is_empty(),
                BAD
            );
        } else {
            ensure!(!binary.is_empty() && manifest.platform != "any", BAD);
        }
        Ok(Self {
            manifest,
            signer: digest(&public),
            binary,
        })
    }
}

pub(super) fn pick() -> Result<Vec<u8>> {
    use std::io::Read;
    let path = rfd::FileDialog::new()
        .set_title("Choose a signed offline extension")
        .add_filter("Agent Harness package", &["ahplugin"])
        .pick_file()
        .context("No extension selected.")?;
    // Let the local-only opener reject remote paths and links before looking
    // up metadata. Inspecting the raw picker path first could touch a share.
    ensure!(path.extension().is_some_and(|v| v == "ahplugin"), BAD);
    let file = crate::local_model::open_local(&path)
        .map_err(|_| anyhow::anyhow!("Choose a regular local package."))?;
    let mut bytes = Vec::new();
    file.take(FILE_LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= FILE_LIMIT, BAD);
    Ok(bytes)
}

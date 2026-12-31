//! Only the extension registry can supply executable provider bytes. The
//! release journal stores a digest and destination, never the script itself.
use super::*;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Provider {
    schema: u8,
    pub(super) target: String,
    pub(super) notes: String,
    pub(super) stage: String,
    pub(super) butler: String,
    pub(super) butler_digest: String,
    pub(super) pins: BTreeMap<String, String>,
    pub(super) channels: [Vec<String>; 2],
    counts: BTreeMap<String, u64>,
    pub(super) script: String,
    #[serde(skip)]
    pub(super) fingerprint: String,
}

impl Provider {
    pub(super) fn load(project: &Value) -> Result<Self> {
        ensure!(
            crate::plugins::enabled(project, "extension") && crate::extensions::authorized(project),
            "Release extension disabled."
        );
        let mut provider = Self::parse(crate::extensions::release(project)?)?;
        // Bind changes to the connector and other package capabilities too.
        provider.fingerprint = hash(serde_json::to_vec(&json!([
            project["extensionDigest"],
            provider.fingerprint
        ]))?);
        Ok(provider)
    }

    fn parse(config: Value) -> Result<Self> {
        let fingerprint = hash(serde_json::to_vec(&config)?);
        let mut provider: Self = serde_json::from_value(config)?;
        provider.fingerprint = fingerprint;
        ensure!(
            provider.schema == 1
                && !provider.script.trim().is_empty()
                && !provider.script.contains('\0')
                && provider.script.len() <= 24_576,
            "Unsupported paired release provider."
        );
        // Butler accepts options and target:channel syntax on its command line.
        // Accept exactly two plain identifiers for the destination.
        let (owner, slug) = provider
            .target
            .split_once('/')
            .context("Invalid release target.")?;
        for part in [owner, slug] {
            valid_id(part)?;
            ensure!(!part.starts_with('-'), "Invalid release target.");
        }
        for path in [&provider.notes, &provider.stage, &provider.butler] {
            projects::validate_relative(path)?;
        }
        ensure!(
            provider.butler.ends_with("/butler.exe")
                && crate::broker::is_digest(&provider.butler_digest)
                && !provider.pins.is_empty(),
            "Missing publisher pins."
        );
        for (name, pin) in &provider.pins {
            projects::validate_relative(name)?;
            ensure!(crate::broker::is_digest(pin), "Invalid source pin.");
        }
        let mut names = HashSet::new();
        for aliases in &provider.channels {
            ensure!(!aliases.is_empty(), "A channel is missing.");
            for alias in aliases {
                valid_id(alias)?;
                ensure!(
                    !alias.starts_with('-') && names.insert(alias.to_ascii_lowercase()),
                    "Invalid or ambiguous channel."
                );
            }
            projects::validate_relative(&format!("{}.zip", aliases[0]))?;
        }
        ensure!(
            !provider.counts.is_empty(),
            "Missing connector receipt requirements."
        );
        for name in provider.counts.keys() {
            valid_id(name)?;
        }
        Ok(provider)
    }

    pub(super) fn verify(&self, adapter: &Value) -> Result<()> {
        ensure!(
            adapter["provider"] == self.fingerprint && adapter["target"] == self.target,
            "The approved release provider or destination changed. Review a new release."
        );
        let channels = &adapter["channels"];
        ensure!(
            channels.as_array().is_some_and(|v| v.len() == 2)
                && channels[0]["uploadId"] != channels[1]["uploadId"]
                && self.channels.iter().enumerate().all(|(i, aliases)| {
                    let channel = &channels[i];
                    aliases.iter().any(|alias| alias == s(channel, "name"))
                        && n(channel, "uploadId") > 0
                        && n(channel, "head") > 0
                }),
            "Invalid approved channel pair."
        );
        Ok(())
    }

    pub(super) fn sources(&self, repo: &Path) -> Result<()> {
        for (path, pin) in &self.pins {
            ensure!(
                &digest(&projects::within(repo, path, true)?)? == pin,
                "The release dependency at {path} changed. Review it before delivery."
            );
        }
        Ok(())
    }

    pub(super) fn confirmed(&self, receipt: &Value, version: &str) -> bool {
        receipt["done"] == true
            && receipt["version"] == version
            && self.counts.iter().all(|(name, minimum)| {
                receipt["counts"][name.as_str()]
                    .as_u64()
                    .is_some_and(|n| n >= *minimum)
            })
    }
}

#[cfg(test)]
fn fixture_config() -> Value {
    json!({
        "schema":1, "target":"sample/demo", "stage":".stage/uploads",
        "notes":"docs/proof.json", "butler":"tools/butler.exe",
        "butlerDigest":hash("binary"), "pins":{"tools/build.py":hash("source")},
        "channels":[["windows"],["linux","linux64"]], "counts":{"items":1,"drafts":0},
        "script":"pass"
    })
}

#[cfg(test)]
impl Provider {
    pub(in crate::publication) fn fixture() -> Result<(Self, Value)> {
        let provider = Self::parse(fixture_config())?;
        let adapter = json!({"provider":provider.fingerprint,"target":provider.target,
            "channels":[{"name":"windows","uploadId":71,"head":20},{"name":"linux","uploadId":72,"head":30}]});
        Ok((provider, adapter))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_destinations_and_unscoped_commands_are_rejected() {
        for (field, value) in [
            ("schema", json!(2)),
            ("target", json!("--flag/demo")),
            ("target", json!("sample/demo:other")),
            ("target", json!("sample/extra/demo")),
            ("stage", json!("../outside")),
            ("notes", json!(".git/config")),
            ("butler", json!("tools/other.cmd")),
            ("butlerDigest", json!("missing")),
            ("pins", json!({"../source.py":hash("source")})),
            ("pins", json!({})),
            ("channels", json!([["one"], ["ONE"]])),
            ("channels", json!([["a:b"], ["b"]])),
            ("channels", json!([["one"], []])),
            ("counts", json!({})),
            ("script", json!("")),
            ("arguments", json!(["--flag"])),
        ] {
            let mut config = fixture_config();
            config[field] = value;
            assert!(Provider::parse(config).is_err(), "{field}");
        }
    }

    #[test]
    fn consent_cannot_follow_a_replacement_provider_or_new_destination() -> Result<()> {
        let (provider, adapter) = Provider::fixture()?;
        provider.verify(&adapter)?;
        for (field, value) in [
            ("script", json!("# updated\npass")),
            ("target", json!("demo/other")),
            ("counts", json!({"items":0})),
            ("butlerDigest", json!(hash("new tool"))),
            ("pins", json!({"tools/build.py":hash("replacement")})),
        ] {
            let mut config = fixture_config();
            config[field] = value;
            assert!(
                Provider::parse(config)?.verify(&adapter).is_err(),
                "{field}"
            );
        }
        let mut other = adapter.clone();
        other["channels"][0]["name"] = json!("other");
        assert!(provider.verify(&other).is_err());
        let mut other = adapter;
        other["target"] = json!("other/page");
        assert!(provider.verify(&other).is_err());
        Ok(())
    }

    #[test]
    fn dependencies_are_pinned_and_connector_receipts_are_specific() -> Result<()> {
        let (provider, _) = Provider::fixture()?;
        let root = tempfile::tempdir()?;
        let script = root.path().join("tools/build.py");
        fs::create_dir(root.path().join("tools"))?;
        fs::write(&script, b"source")?;
        provider.sources(root.path())?;
        fs::write(&script, b"different")?;
        assert!(provider.sources(root.path()).is_err());
        let mut receipt = json!({"version":"v1","done":true,"counts":{"items":2,"drafts":0}});
        assert!(provider.confirmed(&receipt, "v1"));
        assert!(!provider.confirmed(&receipt, "v2"));
        receipt["counts"]["items"] = json!(0);
        assert!(!provider.confirmed(&receipt, "v1"));
        receipt["counts"] = json!({"items":1});
        assert!(!provider.confirmed(&receipt, "v1"));
        Ok(())
    }
}

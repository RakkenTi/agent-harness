//! Pinned, versioned release metadata shared by the application and portable
//! tool installers. No API accepts a feed, package URL, executable or key from
//! the UI, a project, a worker or a command-line switch.
#[cfg(any(test, not(feature = "rehearsal")))]
mod http;
pub(crate) mod local;
use crate::{Harness, artifacts::digest, broker, projects, storage, store::*};
use anyhow::{Context, Result, bail, ensure};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::json;
#[cfg(test)]
use std::fs;
use std::path::PathBuf;
use std::{
    collections::HashSet,
    io::{self, Read},
    path::Path,
};
use tempfile::NamedTempFile;

use crate::identity::PRODUCT;
const CAP: u64 = 1024 * 1024;
pub(crate) const SCHEMA: i64 = 1;
const EXPIRY: i64 = 31 * 24 * 60 * 60 * 1000;

pub(crate) fn series() -> Result<u32> {
    Ok(1)
}

pub(crate) fn legacy(series: &u32) -> bool {
    *series == 0
}

pub fn installed() -> &'static str {
    #[cfg(feature = "rehearsal")]
    if let Some(version) = option_env!("AGENT_TEST_VERSION") {
        return version;
    }
    env!("CARGO_PKG_VERSION")
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub file: String,
    pub size: u64,
    pub sha256: String,
}
impl Artifact {
    pub fn validate(&self, suffix: &str) -> Result<()> {
        ensure!(
            self.size > 0
                && self.size <= 2 * 1024 * 1024 * 1024
                && broker::is_digest(&self.sha256)
                && self.sha256 == self.sha256.to_ascii_lowercase(),
            "Invalid package size or SHA-256."
        );
        ensure!(
            self.file.ends_with(suffix)
                && self.file.len() <= 150
                && !self.file.contains("..")
                && self
                    .file
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
            "Invalid release filename."
        );
        projects::validate_relative(&self.file)
    }
    pub fn verify(&self, path: &Path) -> Result<()> {
        ensure!(
            path.is_file() && path.metadata()?.len() == self.size && digest(path)? == self.sha256,
            "Package is incomplete or failed SHA-256 verification."
        );
        Ok(())
    }
}
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Release {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<Transition>,
    pub version: String,
    pub minimum: String,
    pub schema: i64,
    pub protocol: i64,
    pub notes: String,
    pub artifact: Artifact,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_api: Option<u32>,
}
// Only a deliberately built bridge can cross a release series. Both the
// signed catalog and the current binary must name the same destination.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    pub series: u32,
    pub source_sha256: String,
}
fn stable(value: &str) -> Result<Version> {
    let v = Version::parse(value)?;
    ensure!(
        v.pre.is_empty() && v.build.is_empty(),
        "Only stable Harness releases are supported."
    );
    Ok(v)
}
impl Release {
    pub fn upgrade_from(&self, from: &str) -> Result<bool> {
        // A manual, standalone installation cannot adopt another product or series.
        ensure!(self.transition.is_none(), "This build cannot switch release series.");
        self.compatible(from, None)
    }
    fn compatible(&self, from: &str, bridge: Option<(u32, &str, &str)>) -> Result<bool> {
        let current = stable(from)?;
        let next = stable(&self.version)?;
        ensure!(
            self.protocol == broker::PROTOCOL
                && self.schema == SCHEMA
                && self.plugin_api.unwrap_or(1) == crate::plugins::API
                && stable(&self.minimum)? <= current,
            "Incompatible supervisor, helper, plugin API or database version. Keep the current build."
        );
        if let Some(t) = &self.transition {
            let (series, pin, source) = bridge.context("No series transition is configured.")?;
            ensure!(
                series.checked_add(1) == Some(t.series)
                    && from == self.minimum
                    && next < current
                    && source == t.source_sha256
                    && source != self.artifact.sha256
                    && pin == format!("{}@{}@{}", t.series, self.version, self.artifact.sha256),
                "The release series, source image or target does not match the approved transition."
            );
            return Ok(true);
        }
        ensure!(
            next >= current,
            "The advertised version is older than this installation."
        );
        Ok(next > current)
    }
}
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub name: String,
    pub version: String,
    pub executable: String,
    pub artifact: Artifact,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vc14_minimum: Option<[u32; 4]>,
}
#[derive(Default, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    #[default]
    Stable,
    Experimental,
}
impl Channel {
    pub fn stable(&self) -> bool {
        *self == Self::Stable
    }
    fn key(self, root: [u8; 32]) -> String {
        self.series_key(root, series().expect("validated release series"))
    }
    fn series_key(self, root: [u8; 32], number: u32) -> String {
        let base = match self {
            Self::Stable => hash(root),
            Self::Experimental => hash(format!("experimental/{}", hash(root))),
        };
        if number == 0 {
            base
        } else {
            hash(format!("series/{number}/{base}"))
        }
    }
}
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    #[serde(default, skip_serializing_if = "legacy")]
    pub series: u32,
    // Preserve the existing stable receipt fingerprint and replay counter.
    #[serde(default, skip_serializing_if = "Channel::stable")]
    pub channel: Channel,
    pub product: String,
    pub platform: String,
    pub arch: String,
    pub issued: i64,
    pub expires: i64,
    pub sequence: i64,
    pub release: Option<Release>,
    pub tools: Vec<Tool>,
}
pub const TOOLS: &[&str] = &[
    "codex",
    "git",
    "godot",
    "ffmpeg",
    "ffprobe",
    "python",
    "pdftotext",
    "node",
    "cargo",
];
impl Catalog {
    fn validate(&self, at: Option<i64>) -> Result<()> {
        ensure!(
            self.series == series()?
                && self.product == PRODUCT
                && self.platform == std::env::consts::OS
                && self.arch == std::env::consts::ARCH,
            "Wrong product, Windows platform or processor architecture."
        );
        ensure!(
            self.sequence > 0
                && self.issued > 0
                && self.issued < self.expires
                && self.expires - self.issued <= EXPIRY,
            "Invalid validity period or release sequence."
        );
        if let Some(stamp) = at {
            ensure!(
                self.issued <= stamp.saturating_add(60_000) && stamp < self.expires,
                "Release metadata is expired or not yet valid."
            );
        }
        if let Some(r) = &self.release {
            r.artifact.validate(".exe")?;
            ensure!(
                (if r.transition.is_some() {
                    self.channel.stable() && self.tools.is_empty() && r.upgrade_from(installed())?
                } else {
                    stable(&r.version)? > stable(&r.minimum)?
                }) && !r.notes.trim().is_empty()
                    && r.notes.len() <= 12000
                    && !r
                        .notes
                        .chars()
                        .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n')),
                "Invalid update metadata."
            );
        }
        let mut seen = HashSet::new();
        for t in &self.tools {
            t.artifact.validate(".zip")?;
            ensure!(
                t.vc14_minimum
                    .is_none_or(|v| v[0] == 14 && v.iter().all(|n| *n <= 65535)),
                "Invalid x64 runtime version."
            );
            projects::validate_relative(&t.executable)?;
            ensure!(
                TOOLS.contains(&t.name.as_str())
                    && seen.insert(t.name.as_str())
                    && !t.executable.contains('\\')
                    && t.executable.rsplit('/').next() == Some(&format!("{}.exe", t.name))
                    && t.version.len() < 100,
                "Unrecognized or duplicate tool or invalid entry point."
            );
            Version::parse(&t.version)?;
        }
        Ok(())
    }
}

#[derive(Clone)]
enum Source {
    #[cfg(any(test, not(feature = "rehearsal")))]
    Https(tauri::Url),
    Local(PathBuf),
}
#[derive(Clone)]
pub struct Feed {
    source: Source,
    root: [u8; 32],
}
pub struct Verified {
    pub catalog: Catalog,
    pub document: Vec<u8>,
}
impl Feed {
    pub fn configured() -> Result<Self> {
        #[cfg(not(feature = "rehearsal"))]
        {
            let endpoint=option_env!("HARNESS_DESKTOP_RELEASE_FEED").context("This build has no verified update source. Use the manual installer. Automatic installation is disabled.")?;
            let pin = option_env!("HARNESS_DESKTOP_RELEASE_PUBLIC_KEY")
                .context("Missing update verification key. Installation is disabled.")?;
            let key = broker::key_bytes(pin)?;
            if endpoint == "private" {
                let home = crate::process::known_folder(
                    &windows_sys::Win32::UI::Shell::FOLDERID_LocalAppData,
                )?;
                return Self::private(&home, key);
            }
            Ok(Self {
                source: Source::Https(http::endpoint(endpoint)?),
                root: key,
            })
        }
        #[cfg(feature = "rehearsal")]
        {
            let directory = option_env!("AGENT_TEST_FEED")
                .context("No local rehearsal feed. Signed installation is disabled.")?;
            let pin =
                option_env!("AGENT_TEST_PUBLIC_KEY").context("No local rehearsal signing root.")?;
            Self::local(Path::new(directory), broker::key_bytes(pin)?)
        }
    }
    #[cfg(any(test, not(feature = "rehearsal")))]
    fn private(local_data: &Path, root: [u8; 32]) -> Result<Self> {
        Self::local(&local_data.join(PRODUCT).join("Signed updates"), root)
    }
    pub fn local(path: &Path, root: [u8; 32]) -> Result<Self> {
        Ok(Self {
            source: Source::Local(local::location(path)?),
            root,
        })
    }
    fn stream(&self, name: &str) -> Result<Box<dyn Read>> {
        match &self.source {
            #[cfg(any(test, not(feature = "rehearsal")))]
            Source::Https(url) => Ok(Box::new(http::open(url, name)?)),
            Source::Local(root) => Ok(Box::new(local::open(root, name)?)),
        }
    }
    // Installed packages retain the exact signed catalog as a receipt. Its
    // expiry limits new downloads, not offline use of verified installed bytes.
    pub fn verify(&self, document: Vec<u8>, at: Option<i64>) -> Result<Verified> {
        ensure!(
            document.len() <= CAP as usize,
            "Signed catalog exceeds 1 MiB."
        );
        let value = broker::verify_document(&document, &self.root, "catalog").map_err(|_| {
            anyhow::anyhow!(
                "Release signature is missing or invalid. No installation was attempted."
            )
        })?;
        let catalog: Catalog = serde_json::from_value(value)?;
        catalog.validate(at)?;
        Ok(Verified { catalog, document })
    }
    pub fn fetch(&self, h: &Harness) -> Result<Verified> {
        self.fetch_channel(h, Channel::Stable)
    }
    pub fn fetch_channel(&self, h: &Harness, channel: Channel) -> Result<Verified> {
        let mut bytes = vec![];
        self.stream(match channel {
            Channel::Stable => "catalog.json",
            Channel::Experimental => "catalog-experimental.json",
        })?
        .take(CAP + 1)
        .read_to_end(&mut bytes)?;
        let doc = self.verify(bytes, Some(now()))?;
        ensure!(
            doc.catalog.channel == channel,
            "Wrong signed release channel."
        );
        let seq = doc.catalog.sequence;
        let fingerprint = hash(serde_json::to_vec(&doc.catalog)?);
        let key = channel.key(self.root);
        h.write(|tx| {
            if let Some(row) = tx.find("trustedCatalog", &key)? {
                ensure!(
                    seq > n(&row, "sequence")
                        || (seq == n(&row, "sequence") && row["hash"] == fingerprint),
                    "The update source returned an older or conflicting signed catalog."
                );
            }
            tx.put(
                "trustedCatalog",
                &json!({"id":key,"sequence":seq,"hash":fingerprint}),
            )
        })?;
        Ok(doc)
    }
    pub fn current(&self, tx: &Tx, doc: &Verified) -> Result<()> {
        let data = self.verify(doc.document.clone(), Some(now()))?;
        let key = data.catalog.channel.key(self.root);
        let row = tx.get("trustedCatalog", &key)?;
        let fingerprint = hash(serde_json::to_vec(&data.catalog)?);
        ensure!(
            row["hash"] == fingerprint
                && row["sequence"] == data.catalog.sequence
                && fingerprint == hash(serde_json::to_vec(&doc.catalog)?),
            "Signed catalog changed. Check for a new version."
        );
        Ok(())
    }
    pub fn download(&self, item: &Artifact, dir: &Path, reserve: u64) -> Result<NamedTempFile> {
        item.validate(if item.file.ends_with(".zip") {
            ".zip"
        } else {
            ".exe"
        })?;
        ensure!(
            storage::free(dir)? >= item.size.saturating_add(reserve),
            "Insufficient free space. No files were replaced."
        );
        let mut temp = NamedTempFile::new_in(dir)?;
        let mut source = self.stream(&item.file)?.take(item.size + 1);
        if io::copy(&mut source, &mut temp)? != item.size {
            bail!("Download interrupted or unexpected package length. Retry when connected.");
        }
        temp.as_file().sync_all()?;
        item.verify(temp.path())?;
        Ok(temp)
    }
}
#[cfg(test)]
mod tests;

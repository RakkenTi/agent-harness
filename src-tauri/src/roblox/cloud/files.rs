//! Read an exact, bounded export once through the native local-file guard.
//! Neither a path from the webview nor a filename from Roblox is accepted.
use super::Kind;
use anyhow::{Context, Result, ensure};
use std::{
    io::{Cursor, Read},
    path::Path,
};

const LIMIT: u64 = 20_000_000;
const INVALID: &str = "Choose a valid local Studio export or PNG inside this project, at most 20 MB. Check the file for private material.";
pub(super) struct Upload {
    pub name: String,
    pub extension: &'static str,
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
    pub digest: String,
}

impl Upload {
    pub fn pick(project: &Path, kind: Kind) -> Result<Self> {
        let picker = rfd::FileDialog::new().set_directory(project);
        let path = if kind == Kind::Image {
            picker
                .set_title("Choose a PNG for Roblox")
                .add_filter("PNG image", &["png"])
        } else {
            picker
                .set_title("Choose a Studio place export")
                .add_filter("Roblox place", &["rbxl", "rbxlx"])
        }
        .pick_file()
        .context("File selection cancelled.")?;
        Self::selected(project, &path, kind).map_err(|_| anyhow::anyhow!(INVALID))
    }

    fn selected(project: &Path, path: &Path, kind: Kind) -> Result<Self> {
        let root = crate::process::display(project);
        let file = crate::local_model::open_local(path)?;
        let display = crate::process::display(path);
        let relative = Path::new(&display).strip_prefix(&root)?;
        let name = relative.to_str().context(INVALID)?;
        ensure!(
            !crate::secrets::private(name)
                && crate::secrets::redact(name) == name
                && name.len() <= 240
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || r" ._-/\()+".contains(c))
        );
        let size = file.metadata()?.len();
        ensure!((1..=LIMIT).contains(&size));
        let mut bytes = Vec::with_capacity(size as usize);
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 == size);
        Self::validate(name, kind, bytes)
    }

    pub fn validate(name: &str, kind: Kind, bytes: Vec<u8>) -> Result<Self> {
        ensure!((1..=LIMIT).contains(&(bytes.len() as u64)));
        let ext = name
            .rsplit_once('.')
            .context(INVALID)?
            .1
            .to_ascii_lowercase();
        let (extension, content_type) = match (kind, ext.as_str()) {
            (Kind::Image, "png") => {
                ensure!(
                    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                        && bytes.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82")
                );
                let (w, h) =
                    image::ImageReader::with_format(Cursor::new(&bytes), image::ImageFormat::Png)
                        .into_dimensions()?;
                ensure!((1..=4096).contains(&w) && (1..=4096).contains(&h));
                ("png", "image/png")
            }
            (Kind::Save | Kind::Publish, "rbxl") => {
                ensure!(bytes.len() > 32 && bytes.starts_with(b"<roblox!\x89\xff\r\n\x1a\n"));
                ("rbxl", "application/octet-stream")
            }
            (Kind::Save | Kind::Publish, "rbxlx") => {
                let xml = std::str::from_utf8(&bytes)?
                    .trim_start_matches('\u{feff}')
                    .trim();
                let xml = if xml.starts_with("<?xml ") {
                    xml.split_once("?>").context(INVALID)?.1.trim_start()
                } else {
                    xml
                };
                ensure!(
                    xml.starts_with("<roblox ")
                        && xml.ends_with("</roblox>")
                        && !xml.contains("<!DOCTYPE")
                );
                ("rbxlx", "application/xml")
            }
            _ => anyhow::bail!(INVALID),
        };
        crate::secrets::inspect(bytes.as_slice())?;
        Ok(Self {
            name: name.into(),
            extension,
            content_type,
            digest: crate::store::hash(&bytes),
            bytes,
        })
    }

    pub fn review(&self) -> String {
        format!(
            "File · {}\n{} bytes\nSHA-256\n{}\n\nThe complete export, including any scripts or metadata, will leave this computer. Only continue after reviewing its contents and rights.",
            self.name,
            self.bytes.len(),
            self.digest
        )
    }
}

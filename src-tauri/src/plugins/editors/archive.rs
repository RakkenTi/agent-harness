//! The desktop supplies an already pinned, installed Settings ZIP. Enforce
//! the same exact members as editor_setup.py before using any bytes.
use super::*;
use std::io::Cursor;
use zip::{CompressionMethod, ZipArchive};

const BLENDER: &[&str] = &[
    "blender_manifest.toml",
    "__init__.py",
    "bridge.py",
    "timing.py",
    "background.py",
    "preview.py",
    "COPYING",
];
const GODOT: &[&str] = &[
    "plugin.cfg",
    "plugin.gd",
    "scene_report.gd",
    "playtest.gd",
    "playtest_metrics.gd",
    "playtest_options.gd",
    "playtest_output.gd",
    "playtest_panel.gd",
    "playtest_review.gd",
    "playtest_video.gd",
];

pub(super) struct Package {
    pub digest: String,
    pub files: BTreeMap<String, Vec<u8>>,
}

pub(super) fn load(editor: Editor, bytes: &[u8]) -> Result<Package> {
    ensure!((1..=1024 * 1024).contains(&bytes.len()));
    let (names, prefix) = match editor {
        Editor::Blender => (BLENDER, ""),
        Editor::Godot => (GODOT, "addons/agent_scene/"),
    };
    let mut zip = ZipArchive::new(Cursor::new(bytes))?;
    ensure!(zip.len() == names.len());
    let mut files = BTreeMap::new();
    for i in 0..zip.len() {
        let member = zip.by_index(i)?;
        let name = member
            .name()
            .strip_prefix(prefix)
            .context("Bad editor archive path.")?
            .to_owned();
        ensure!(
            names.contains(&name.as_str())
                && member.is_file()
                && member.unix_mode().is_some_and(|m| m & 0o170000 == 0o100000)
                && member.compression() == CompressionMethod::Stored
                && (1..=524288).contains(&member.size())
        );
        let mut data = Vec::new();
        member.take(524289).read_to_end(&mut data)?;
        ensure!(!data.is_empty() && data.len() <= 524288 && files.insert(name, data).is_none());
    }
    Ok(Package {
        digest: hash(bytes),
        files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn only_exact_regular_bridge_members_are_admitted() -> Result<()> {
        let zip = |members: &[&str]| -> Result<Vec<u8>> {
            let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
            for name in members {
                archive.start_file(
                    *name,
                    zip::write::SimpleFileOptions::default()
                        .compression_method(CompressionMethod::Stored),
                )?;
                archive.write_all(b"fixture")?;
            }
            Ok(archive.finish()?.into_inner())
        };
        let expected = zip(BLENDER)?;
        assert_eq!(load(Editor::Blender, &expected)?.files.len(), BLENDER.len());
        assert!(load(Editor::Godot, &expected).is_err());
        let mut changed = BLENDER.to_vec();
        changed[0] = "../other";
        assert!(load(Editor::Blender, &zip(&changed)?).is_err());
        assert!(load(Editor::Blender, &zip(&BLENDER[..3])?).is_err());
        Ok(())
    }
}

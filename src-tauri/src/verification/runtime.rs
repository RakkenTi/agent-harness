//! Select test suites by changed inputs. Each affected runtime has its own
//! evidence and critic requirement. A generic runtime result cannot replace it.
use std::{collections::BTreeSet, path::Path};

pub(crate) fn tool(key: &str) -> Option<&'static str> {
    match key {
        "runtime-python" => Some("python"),
        "runtime-node" => Some("node"),
        "runtime-cargo" => Some("cargo"),
        _ => None,
    }
}

fn configuration(path: &str) -> Option<&'static str> {
    let file = path.rsplit('/').next()?;
    match file {
        "cmakelists.txt" | "cmakecache.txt" | "cmakepresets.json" => Some("build-cmake"),
        "meson_options.txt" | "meson.build" | "meson.options" => Some("build-meson"),
        "makefile" | "gnumakefile" | "configure.ac" | "build.gradle" | "build.gradle.kts"
        | "pom.xml" | "build.xml" | "dockerfile" => Some("build-configuration"),
        "pyproject.toml" | "poetry.lock" | "uv.lock" | "pdm.lock" | "pipfile" | "pipfile.lock"
        | "setup.cfg" | "setup.py" | "tox.ini" => Some("dependencies-python"),
        "package.json"
        | "package-lock.json"
        | "npm-shrinkwrap.json"
        | "pnpm-lock.yaml"
        | "yarn.lock"
        | "bun.lock"
        | "bun.lockb" => Some("dependencies-node"),
        _ if file.ends_with(".cmake") => Some("build-cmake"),
        _ if (file.ends_with(".txt") || file.ends_with(".in") || file.ends_with(".pip"))
            && (["requirement", "constraint", "dependencies"]
                .iter()
                .any(|name| file.contains(name))
                || path
                    .split('/')
                    .any(|d| matches!(d, "requirements" | "constraints"))) =>
        {
            Some("dependencies-python")
        }
        _ => None,
    }
}

pub(super) fn documentation(path: &str) -> bool {
    let lower = path.to_ascii_lowercase().replace('\\', "/");
    matches!(
        lower.rsplit_once('.').map(|(_, ext)| ext),
        Some("txt" | "md" | "rst")
    ) && configuration(&lower).is_none()
}

// Text can be configuration or application data. Only conventional prose
// locations and names can skip suite discovery when no runtime was requested.
fn conventional_document(path: &str) -> bool {
    if !documentation(path) {
        return false;
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = name.rsplit_once('.').map_or(name, |(base, _)| base);
    path.starts_with("docs/")
        || path.starts_with("documentation/")
        || !path.contains('/')
            && matches!(
                stem,
                "readme"
                    | "license"
                    | "licence"
                    | "notice"
                    | "authors"
                    | "contributing"
                    | "changelog"
                    | "guide"
                    | "notes"
                    | "security"
                    | "code_of_conduct"
            )
}

// A loose export folder can contain earlier unrelated outputs. Only read
// flat inventories here. Nested packages, test/configuration files or
// unknown entries always require the normal combined project checks.
fn export_folder(root: &Path, paths: &[String]) -> Option<()> {
    let mut previous_media = false;
    let mut previous_script = false;
    for entry in root.read_dir().ok()? {
        let item = entry.ok()?;
        let name = item.file_name().into_string().ok()?;
        if name == ".git" {
            continue;
        }
        if !item.file_type().ok()?.is_file() {
            return None;
        }
        if paths.contains(&name) {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if super::asset(&name).is_some() {
            previous_media = true;
        } else if lower.ends_with(".py")
            && !lower.starts_with("test")
            && !lower.ends_with("_test.py")
            && !lower.starts_with("__")
            && !matches!(
                lower.as_str(),
                "setup.py" | "conftest.py" | "manage.py" | "sitecustomize.py" | "usercustomize.py"
            )
        {
            previous_script = true;
        } else if !conventional_document(&lower) {
            return None;
        }
    }
    (!previous_script || previous_media).then_some(())
}

// Never dismiss a tracked edit, deletion, or a change to any delivered
// byte. This applies only to readers which use isolated, self-contained inputs.
pub(crate) fn independent_additions(
    reviewed: &Path,
    combined: &Path,
    owned: &[String],
    differences: &[String],
) -> anyhow::Result<bool> {
    if owned.is_empty()
        || !owned.iter().any(|name| super::asset(name).is_some())
        || !owned.iter().all(|name| {
            !name.contains(['/', '\\'])
                && matches!(
                    name.rsplit('.')
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .as_str(),
                    "blend"
                        | "py"
                        | "mp4"
                        | "mov"
                        | "m4v"
                        | "webm"
                        | "mkv"
                        | "gif"
                        | "apng"
                        | "avi"
                        | "mpeg"
                        | "mpg"
                        | "ogv"
                        | "wmv"
                        | "flv"
                        | "png"
                        | "jpg"
                        | "jpeg"
                        | "webp"
                        | "bmp"
                        | "wav"
                        | "ogg"
                        | "flac"
                )
        })
        || export_folder(reviewed, owned).is_none()
        || export_folder(combined, owned).is_none()
        || (owned
            .iter()
            .any(|p| p.to_ascii_lowercase().ends_with(".py"))
            && (companion(reviewed, owned).is_none() || companion(combined, owned).is_none()))
    {
        return Ok(false);
    }
    for name in differences {
        if owned.iter().any(|p| p.eq_ignore_ascii_case(name))
            || name.contains(['/', '\\'])
            || reviewed.join(name).try_exists()?
            || !combined.join(name).is_file()
        {
            return Ok(false);
        }
    }
    Ok(true)
}

// A new companion generator beside its own Blender scene in a media-only
// checkout is checked as source. Never substitute this for a project suite.
pub(super) fn companion(root: &Path, paths: &[String]) -> Option<String> {
    let py: Vec<_> = paths
        .iter()
        .filter(|p| p.to_ascii_lowercase().ends_with(".py"))
        .collect();
    if py.len() != 1
        || py[0].contains(['/', '\\'])
        || !paths
            .iter()
            .any(|f| f.eq_ignore_ascii_case(&format!("{}.blend", &py[0][..py[0].len() - 3])))
    {
        return None;
    }
    export_folder(root, paths)?;
    if paths
        .iter()
        .any(|p| p != py[0] && super::asset(p).is_none() && !documentation(p))
    {
        return None;
    }
    Some(py[0].clone())
}

pub(crate) fn expand(root: &Path, paths: &[String], checks: &mut BTreeSet<String>) {
    let companion = companion(root, paths);
    let explicit = checks.contains("runtime");
    let mut shared = paths.is_empty() && explicit;
    for path in paths {
        let lower = path.to_ascii_lowercase().replace('\\', "/");
        let name = lower.rsplit('/').next().unwrap_or("");
        let extension = name.rsplit_once('.').map_or("", |(_, s)| s);
        let configuration = configuration(&lower);
        if let Some(gate) = configuration {
            checks.insert(gate.to_owned());
            checks.insert("runtime".into());
        }
        let check = match (name, extension, configuration) {
            (_, "py", _) if companion.as_ref() == Some(path) => "blender-source",
            (_, "py" | "pyw" | "pyi" | "pyx" | "pyz", _) | (_, _, Some("dependencies-python")) => {
                "runtime-python"
            }
            (
                _,
                "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "vue" | "svelte",
                _,
            )
            | (_, _, Some("dependencies-node")) => "runtime-node",
            ("cargo.toml" | "cargo.lock" | "rust-toolchain.toml" | "rust-toolchain", _, _)
            | (_, "rs", _) => "runtime-cargo",
            (_, "cs", _) if root.join("project.godot").is_file() => "parser",
            (
                _,
                "tscn" | "scn" | "gd" | "tres" | "godot" | "gdshader" | "gdextension"
                | "gdshaderinc" | "gdignore",
                _,
            ) => "parser",
            (_, "c" | "cpp" | "cc" | "cxx" | "h" | "hpp", _)
                if root.join("CMakeLists.txt").is_file() =>
            {
                "build-cmake"
            }
            (
                _,
                "cs" | "java" | "go" | "php" | "rb" | "swift" | "kt" | "kts" | "scala" | "c"
                | "cpp" | "cc" | "cxx" | "h" | "hpp" | "sh" | "ps1" | "bat" | "cmd" | "lua",
                _,
            ) => "runtime-unsupported",
            _ => {
                shared |= explicit || !conventional_document(&lower);
                continue;
            }
        };
        checks.insert(check.into());
        checks.insert("runtime".into());
    }
    // A recognized language only accounts for its own files. A shared input
    // can affect any root suite, including ones absent from the patch.
    if shared {
        for (file, gate) in [
            ("Cargo.toml", "runtime-cargo"),
            ("package.json", "runtime-node"),
            ("project.godot", "parser"),
        ] {
            if root.join(file).is_file() {
                checks.insert(gate.into());
            }
        }
        if ["pyproject.toml", "setup.py", "requirements.txt", "Pipfile"]
            .iter()
            .any(|name| root.join(name).is_file())
            || (companion.is_none() && python_sources(root))
            || root.join("tests").is_dir()
                && (!checks.iter().any(|key| tool(key).is_some()) && !checks.contains("parser")
                    || python_tests(&root.join("tests")))
        {
            checks.insert("runtime-python".into());
        }
        if checks.contains("parser") || checks.iter().any(|key| tool(key).is_some()) {
            checks.insert("runtime".into());
        }
    }
}

fn python_sources(root: &Path) -> bool {
    root.read_dir().is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("py"))
        })
    })
}

fn python_tests(dir: &Path) -> bool {
    // Include nested unittest packages. A directory we cannot enumerate must
    // not silently remove an otherwise applicable test requirement.
    ignore::WalkBuilder::new(dir)
        .standard_filters(false)
        .follow_links(false)
        .build()
        .any(|entry| match entry {
            Ok(e) => e
                .path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("py")),
            Err(_) => true,
        })
}

pub(super) fn unavailable(key: &str) -> Option<&'static str> {
    match key {
        "dependencies-python" => Some(
            "Python dependency inputs changed. The isolated standard-library suite cannot verify installation or dependency compatibility. Keep this change pending until a compatible isolated dependency check is available.",
        ),
        "dependencies-node" => Some(
            "JavaScript dependency inputs changed. A Node test alone cannot verify installation and lockfile compatibility. Keep the change pending for an isolated dependency check.",
        ),
        "build-cmake" => Some(
            "CMake build inputs changed. An isolated CMake configure, build and test are required before acceptance.",
        ),
        "build-meson" | "build-configuration" => Some(
            "Build configuration changed. An isolated build check is required before acceptance.",
        ),
        "audio-export" => Some(
            "Include an exported audio file such as WAV, OGG or FLAC in the same assignment as the sound source. Test that the export matches the implementation. A different assignment's recording cannot verify it.",
        ),
        "motion-export" => Some(
            "Include a playable animation export in the same assignment as the generator. A still image or another worker's animation cannot verify motion.",
        ),
        "visual-export" => Some(
            "Include a rendered image or model in the same assignment as the visual source. Test that the export matches the implementation. A different assignment's preview cannot verify it.",
        ),
        "runtime-unsupported" => Some(
            "A changed source language has no matching isolated runtime. A test from another language cannot verify it.",
        ),
        _ => None,
    }
}

#[test]
fn standalone_delivery_keeps_assignments_separate_from_dependencies() -> anyhow::Result<()> {
    let clean = tempfile::tempdir()?;
    let staged = tempfile::tempdir()?;
    let owned = ["Box.blend", "box.py", "Demo.mp4"].map(String::from);
    for name in &owned {
        std::fs::write(clean.path().join(name), "verified")?;
        std::fs::write(staged.path().join(name), "verified")?;
    }
    let mut additions = vec!["poster.png".to_owned(), "older_model.py".to_owned()];
    for name in &additions {
        std::fs::write(staged.path().join(name), "unrelated")?;
    }
    let isolated =
        |changes: &[String]| independent_additions(clean.path(), staged.path(), &owned, changes);
    assert!(isolated(&additions)?);
    assert_eq!(companion(staged.path(), &owned).as_deref(), Some("box.py"));
    for file in [
        "test_render.py",
        "setup.py",
        "conftest.py",
        "pyproject.toml",
        "project.godot",
        "package.json",
        "requirements.txt",
        "tools.js",
    ] {
        let item = staged.path().join(file);
        std::fs::write(&item, "new input")?;
        additions.push(file.to_owned());
        assert!(!isolated(&additions)?, "{file}");
        assert!(companion(staged.path(), &owned).is_none(), "{file}");
        std::fs::remove_file(item)?;
        additions.pop();
    }
    assert!(!isolated(&["box.py".into()])?);
    assert!(!isolated(&["deleted.png".into()])?);
    std::fs::write(clean.path().join("poster.png"), "previous version")?;
    assert!(!isolated(&additions)?);
    std::fs::create_dir(staged.path().join("tests"))?;
    assert!(companion(staged.path(), &owned).is_none());
    Ok(())
}

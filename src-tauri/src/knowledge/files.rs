//! Bounded, read-only project conventions. No shell, package manager,
//! external links, environment interpolation, or user-supplied file paths.
use super::*;
use std::{
    fs::{self, File},
    io::Read,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    GetFileInformationByHandle,
};

const LIMIT: u64 = 64 * 1024;
const FIXED: &[(&str, &str, &str)] = &[
    ("README.md", "onboarding", "Project overview"),
    ("CONTRIBUTING.md", "onboarding", "Contributing"),
    ("DEVELOPMENT.md", "onboarding", "Development setup"),
    ("BUILD.md", "onboarding", "Build instructions"),
    ("TESTING.md", "onboarding", "Testing guide"),
    ("ARCHITECTURE.md", "onboarding", "Architecture overview"),
    ("docs/README.md", "onboarding", "Documentation"),
    ("docs/architecture.md", "onboarding", "Project architecture"),
    ("docs/testing.md", "onboarding", "Testing notes"),
    ("docs/conventions.md", "onboarding", "Project conventions"),
    ("docs/requirements.md", "onboarding", "Project requirements"),
    ("docs/decisions.md", "onboarding", "Decision log"),
    ("AGENTS.md", "instruction", "Agent instructions"),
    (
        ".github/copilot-instructions.md",
        "instruction",
        "Repository instructions",
    ),
    ("project.godot", "engine", "Godot"),
    ("blender_manifest.toml", "engine", "Blender extension"),
    ("ProjectSettings/ProjectVersion.txt", "engine", "Unity"),
    ("package.json", "tool", "JavaScript package"),
    ("Cargo.toml", "tool", "Rust and Cargo"),
    ("pyproject.toml", "tool", "Python project"),
    ("requirements.txt", "tool", "Python requirements"),
    ("go.mod", "tool", "Go modules"),
    ("CMakeLists.txt", "tool", "CMake"),
    ("deno.json", "tool", "Deno"),
    ("pom.xml", "tool", "Maven"),
    ("build.gradle.kts", "tool", "Gradle"),
    ("build.gradle", "tool", "Gradle"),
    ("Makefile", "tool", "Make"),
];

pub(super) fn indexed(tx: &Tx, project: &str) -> Result<Vec<String>> {
    let mut q = tx.0.prepare_cached(
        "SELECT path FROM files WHERE project=? AND size>=0 AND length(path)<=200
        AND (lower(path) GLOB '*.uproject' OR lower(path) GLOB '*.csproj'
        OR lower(path) GLOB '*.blend' OR lower(path) GLOB '*/project.godot'
        OR lower(path) GLOB '*/blender_manifest.toml'
        OR (lower(path) GLOB '*/projectsettings/projectversion.txt'
            AND lower(path)<>'projectsettings/projectversion.txt'))
        ORDER BY lower(path) GLOB '*.blend', length(path)-length(replace(path,'/','')), path LIMIT 9",
    )?;
    Ok(q.query_map([project], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
fn fixed(path: &str) -> bool {
    FIXED
        .iter()
        .any(|(name, _, _)| name.eq_ignore_ascii_case(path))
}

pub(super) fn still_indexed(tx: &Tx, project: &str, path: &str) -> Result<bool> {
    if fixed(path) {
        return Ok(true);
    }
    Ok(tx
        .0
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM files WHERE project=? AND path=? AND size>=0)",
        )?
        .query_row([project, path], |r| r.get(0))?)
}

fn engine_name(path: &str) -> &str {
    let unity = "ProjectSettings/ProjectVersion.txt";
    if path.eq_ignore_ascii_case(unity)
        || path
            .to_ascii_lowercase()
            .ends_with("/projectsettings/projectversion.txt")
    {
        unity
    } else {
        path.rsplit('/').next().unwrap_or(path)
    }
}

fn descriptor(path: &str) -> Option<(&'static str, &'static str)> {
    if let Some((_, kind, title)) = FIXED
        .iter()
        .find(|(name, _, _)| name.eq_ignore_ascii_case(path))
    {
        return Some((*kind, *title));
    }
    if path.contains('\\')
        || !clean(path, 200)
        || path.split('/').count() > 6
        || path.split('/').any(|part| {
            part.starts_with('.')
                || secrets::confidential_file(part)
                || matches!(
                    part.to_ascii_lowercase().as_str(),
                    "target"
                        | "node_modules"
                        | "__pycache__"
                        | "dist"
                        | "vendor"
                        | "build"
                        | "gen"
                        | "coverage"
                )
        })
    {
        return None;
    }
    // Nested projects may supply bounded engine hints, never instructions,
    // README excerpts or commands from a dependency.
    if let Some((_, kind, title)) = FIXED
        .iter()
        .find(|(name, kind, _)| *kind == "engine" && name.eq_ignore_ascii_case(engine_name(path)))
    {
        return Some((*kind, *title));
    }
    match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "uproject" => Some(("engine", "Unreal Engine")),
        "blend" => Some(("tool", "Blender file")),
        "csproj" => Some(("tool", ".NET project")),
        _ => None,
    }
}

// Expose only conventional script names. Never retain a command, URL,
// environment variable, dependency registry or raw manifest in the profile.
fn summary(path: &str, title: &str, text: &str) -> Result<(String, Value, usize)> {
    let mut result = format!(
        "{title} is indicated by {path}. Installation and runtime support have not been checked."
    );
    let mut signals = json!({});
    let mut line = 1;
    if path.eq_ignore_ascii_case("package.json") {
        let manifest: Value = serde_json::from_str(text)?;
        ensure!(manifest.is_object(), "Invalid package manifest.");
        let tasks = [
            "build",
            "test",
            "check",
            "dev",
            "lint",
            "format",
            "typecheck",
            "start",
        ]
        .into_iter()
        .filter(|task| manifest["scripts"][*task].is_string())
        .collect::<Vec<_>>();
        if !tasks.is_empty() {
            result.push_str(&format!("\nDeclared scripts include {}.", tasks.join(", ")));
        }
        let count = ["dependencies", "devDependencies"]
            .iter()
            .filter_map(|&k| manifest[k].as_object())
            .map(|m| m.len())
            .sum::<usize>();
        if count > 0 {
            result.push_str(&format!(
                "\n{count} dependency declarations. Installed packages have not been checked."
            ));
        }
    }
    if let Some((version, source_line, dotnet)) = engine_hint(path, text) {
        result.push_str(&format!(
            "\nVersion reference in the project file · {version}."
        ));
        signals["version"] = json!(version);
        line = source_line;
        if dotnet {
            signals["dotnet"] = json!(true);
            result.push_str("\nThe project declares C# support. Check the .NET editor and SDK.");
        }
    }
    Ok((result, signals, line))
}

// Only preserve a bounded version reference. Values such as registry paths,
// local editor identifiers, resources and application names are excluded.
fn engine_hint(path: &str, text: &str) -> Option<(String, usize, bool)> {
    let lower = engine_name(path).to_ascii_lowercase();
    if lower.ends_with(".uproject") {
        let manifest: Value = serde_json::from_str(text).ok()?;
        let value = manifest["EngineAssociation"].as_str()?;
        return version(value).map(|v| (v, 1, false));
    }
    let mut application = false;
    for (i, raw) in text.lines().enumerate() {
        let raw = raw.trim();
        if raw.starts_with('[') {
            application = raw == "[application]";
        }
        let (field, value) = match lower.as_str() {
            "projectsettings/projectversion.txt" => raw.split_once(':'),
            "project.godot" if application => raw.split_once('='),
            "blender_manifest.toml" => raw.split_once('='),
            _ => None,
        }
        .unwrap_or_default();
        let value = value.trim();
        let (candidate, dotnet) = match (lower.as_str(), field.trim()) {
            ("project.godot", "config/features") => {
                let args = value
                    .strip_prefix("PackedStringArray(")?
                    .strip_suffix(')')?;
                let first = args
                    .split(',')
                    .next()?
                    .trim()
                    .strip_prefix('"')?
                    .strip_suffix('"')?;
                (first, args.split(',').any(|v| v.trim() == "\"C#\""))
            }
            ("blender_manifest.toml", "blender_version_min") => {
                (value.strip_prefix('"')?.strip_suffix('"')?, false)
            }
            ("projectsettings/projectversion.txt", "m_EditorVersion") => {
                (value.split(['a', 'b', 'f', 'p']).next()?, false)
            }
            _ => continue,
        };
        return version(candidate).map(|v| (v, i + 1, dotnet));
    }
    None
}

fn version(value: &str) -> Option<String> {
    let parts = value.split('.').collect::<Vec<_>>();
    ((2..=3).contains(&parts.len())
        && parts
            .iter()
            .all(|s| (1..=4).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())))
    .then(|| value.to_owned())
}

fn read(root: &Path, requested: &str, rows: &Rows, project: &str) -> Result<Option<Value>> {
    let (kind, title) = descriptor(requested).context("Unsupported convention.")?;
    projects::validate_relative(requested)?;
    ensure!(!secrets::confidential_file(requested), "Private file.");
    // Pin each ancestor before looking up the next component.
    let mut parents = Vec::new();
    let mut folder = root.to_owned();
    let mut parts = requested.split('/');
    parts.next_back();
    for dir in parts {
        folder.push(dir);
        if fs::symlink_metadata(&folder).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
            return Ok(None);
        }
        parents.push(projects::identity::identify(&folder)?);
    }
    if fs::symlink_metadata(root.join(requested))
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok(None);
    }
    let path = projects::within(root, requested, true)?;
    let mut file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)?;
    let identity = projects::identity::object_key(&file)?;
    let blend = requested.to_ascii_lowercase().ends_with(".blend");
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The open file denies both writes and deletion throughout inspection.
    ensure!(
        unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0
            && info.nNumberOfLinks == 1
            && file.metadata()?.is_file()
            && (blend || file.metadata()?.len() <= LIMIT),
        "Unsafe or oversized source."
    );
    let rel = fs::canonicalize(&path)?
        .strip_prefix(root)?
        .to_str()
        .context("Invalid path.")?
        .replace('\\', "/");
    ensure!(rel.eq_ignore_ascii_case(requested), "Unexpected path.");
    let key = derived_id(project, "file", &rel.to_ascii_lowercase());
    if blend {
        // Read only a file signature. Do not load scene data, linked assets
        // or script bodies. Compressed/unknown headers remain unverified.
        let mut signature = [0u8; 7];
        file.read_exact(&mut signature)?;
        ensure!(&signature == b"BLENDER", "Unverified scene header.");
        let metadata = file.metadata()?;
        let digest = hash(serde_json::to_vec(&(
            identity,
            metadata.len(),
            metadata.modified()?,
            signature,
        ))?);
        return Ok(Some(
            json!({"id":key,"origin":"file","kind":kind,"title":title,
          "body":"Blender file signature detected. Freshness checks use the header, file identity, size and modification time. Scene contents and runtime compatibility have not been checked.",
          "source":rel,"sourceDigest":digest,"metadataOnly":true}),
        ));
    }
    let mut bytes = Vec::new();
    (&mut file).take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= LIMIT as usize && !bytes.is_empty(),
        "Invalid size."
    );
    let digest = hash(&bytes);
    if let Some(old) = rows.get(&key)
        && old["sourceDigest"] == digest
        && old["source"] == rel
        && (!matches!(kind, "engine" | "tool") || old["signals"].is_object() || yes(old, "hidden"))
    {
        // A content digest rather than a size/mtime pair catches same-size
        // edits. Unchanged files do not need reparsing or a database write.
        return Ok(Some(old.clone()));
    }
    let text = std::str::from_utf8(&bytes)?.trim_start_matches('\u{feff}');
    ensure!(clean(text, LIMIT as usize), "Unsafe content.");
    let (body, signals, line) = if matches!(kind, "instruction" | "onboarding") {
        let line = text.lines().position(|s| !s.trim().is_empty()).unwrap_or(0) + 1;
        let text = text.trim();
        let excerpt = if text.len() > 2048 {
            let mut end = 2048;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}…", &text[..end])
        } else {
            text.into()
        };
        (excerpt, Value::Null, line)
    } else {
        summary(&rel, title, text)?
    };
    ensure!(valid(title, &body), "Invalid excerpt.");
    Ok(Some(
        json!({"id":key,"origin":"file","kind":kind,"title":title,"body":body,
        "source":rel,"sourceDigest":digest,"line":line,"signals":signals}),
    ))
}

pub(super) fn discover(
    p: &Value,
    rows: &Rows,
    mut indexed: Vec<String>,
    excluded: &[String],
    refresh: bool,
) -> Result<(Rows, bool)> {
    let mut partial = indexed.len() > 8;
    indexed.truncate(8);
    let mut paths = BTreeMap::new();
    if refresh {
        for path in FIXED
            .iter()
            .map(|v| v.0)
            .chain(indexed.iter().map(String::as_str))
        {
            paths.insert(path.to_ascii_lowercase(), path);
        }
    }
    for row in rows.values().filter(|r| r["origin"] == "file") {
        let path = s(row, "source");
        if excluded.iter().any(|name| name == path) {
            continue;
        }
        paths.insert(path.to_ascii_lowercase(), path);
    }
    let mut out = Rows::new();
    let root = Path::new(s(p, "root"));
    for (i, path) in paths.values().enumerate() {
        if i >= 40 {
            partial = true;
            break;
        }
        match read(root, path, rows, s(p, "id")) {
            Ok(Some(row)) => {
                out.insert(s(&row, "id").into(), row);
            }
            Ok(None) => (),
            Err(_) => partial = true,
        }
    }
    Ok((out, partial))
}

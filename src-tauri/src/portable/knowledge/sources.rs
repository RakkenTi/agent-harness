//! Allowlisted files only. Never retain manifest commands, package URLs or secrets.
use super::*;
use std::{
    ffi::CString,
    io::{ErrorKind, Read},
    os::unix::fs::MetadataExt,
    path::PathBuf,
};

const LIMIT: usize = 64 * 1024;
const GUIDES: &[(&str, &str)] = &[
    ("README.md", "Project overview"),
    ("AGENTS.md", "Agent instructions"),
    (".github/copilot-instructions.md", "Repository instructions"),
    ("CONTRIBUTING.md", "Contributing"),
    ("DEVELOPMENT.md", "Development setup"),
    ("BUILD.md", "Build instructions"),
    ("TESTING.md", "Testing"),
    ("docs/README.md", "Documentation"),
    ("docs/architecture.md", "Architecture"),
    ("docs/decisions.md", "Decisions"),
    ("docs/requirements.md", "Requirements"),
    ("docs/troubleshooting.md", "Issues and fixes"),
];
const MANIFESTS: &[(&str, &str, &[&str])] = &[
    ("project.godot", "Godot", &["godot", "godot4"]),
    (
        "ProjectSettings/ProjectVersion.txt",
        "Unity",
        &["unity", "Unity"],
    ),
    ("package.json", "Node.js", &["node"]),
    ("Cargo.toml", "Rust and Cargo", &["cargo"]),
    ("pyproject.toml", "Python", &["python3", "python"]),
    ("go.mod", "Go", &["go"]),
    ("CMakeLists.txt", "CMake", &["cmake"]),
    ("deno.json", "Deno", &["deno"]),
    ("pom.xml", "Maven", &["mvn"]),
    ("build.gradle.kts", "Gradle", &["gradle"]),
    ("build.gradle", "Gradle", &["gradle"]),
    ("Makefile", "Make", &["make"]),
];

#[derive(Default)]
pub(super) struct Scan {
    pub items: Items,
    pub tools: BTreeMap<String, bool>,
    pub skills: Vec<String>,
    pub partial: bool,
}

fn open(root: &File, rel: &str, directory: bool) -> Result<File> {
    let mut dir = root.try_clone()?;
    let root_device = dir.metadata()?.dev();
    let mut parts = rel.split('/').peekable();
    while let Some(part) = parts.next() {
        let folder = directory || parts.peek().is_some();
        let flags = if folder {
            libc::O_RDONLY | libc::O_DIRECTORY
        } else {
            libc::O_RDONLY
        };
        dir = files::at(&dir, &CString::new(part)?, flags)?;
        ensure!(
            dir.metadata()?.dev() == root_device,
            "Source crosses a filesystem."
        );
        if folder {
            files::folder_id(&dir)?;
        }
    }
    Ok(dir)
}

fn summary(path: &str, title: &str, text: &str) -> Result<String> {
    let mut body = format!("{path} suggests this project uses {title}.");
    if path == "package.json" {
        let pkg: Value = serde_json::from_str(text)?;
        ensure!(pkg.is_object(), "Invalid package manifest.");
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
        .filter(|name| pkg["scripts"][*name].is_string())
        .collect::<Vec<_>>();
        if !tasks.is_empty() {
            body.push_str(&format!("\nDeclared scripts include {}.", tasks.join(", ")));
        }
        for (key, label) in [
            ("dependencies", "dependencies"),
            ("devDependencies", "development dependencies"),
            ("peerDependencies", "peer dependencies"),
        ] {
            if let Some(map) = pkg[key].as_object() {
                body.push_str(&format!("\nDeclared {label} · {}", map.len()));
            }
        }
    }
    Ok(body)
}

fn read(
    root: &File,
    path: &str,
    title: &str,
    kind: &str,
    project: &str,
    rows: &Items,
) -> Result<(String, Value)> {
    let mut file = open(root, path, false)?;
    let before = file.metadata()?;
    ensure!(
        before.is_file()
            && before.uid() == unsafe { libc::geteuid() }
            && before.nlink() == 1
            && before.mode() & 0o002 == 0
            && before.len() <= LIMIT as u64,
        "Unsafe source."
    );
    let mut text = String::new();
    (&mut file)
        .take(LIMIT as u64 + 1)
        .read_to_string(&mut text)?;
    let after = file.metadata()?;
    ensure!(
        before.len() == text.len() as u64
            && after.len() == before.len()
            && after.nlink() == 1
            && (before.ctime(), before.ctime_nsec()) == (after.ctime(), after.ctime_nsec()),
        "Source changed."
    );
    let key = hash(json!([project, path]).to_string());
    let digest = hash(&text);
    if let Some(old) = rows.get(&key)
        && old["sourceDigest"] == digest
        && old["edited"] != true
    {
        return Ok((key, old.clone()));
    }
    let text = text.trim_start_matches('\u{feff}');
    ensure!(valid(text, LIMIT), "Unsafe content.");
    let line = text.lines().position(|l| !l.trim().is_empty()).unwrap_or(0) + 1;
    let body = if kind == "tool" {
        summary(path, title, text)?
    } else {
        let trimmed = text.trim();
        if trimmed.len() <= 2048 {
            trimmed.to_owned()
        } else {
            format!("{}…", &trimmed[..trimmed.floor_char_boundary(2048)])
        }
    };
    ensure!(valid(&body, 4096), "Unsafe excerpt.");
    Ok((
        key.clone(),
        json!({"project":project,"id":key,"source":path,"sourceDigest":digest,
        "kind":kind,"title":title,"line":line,"body":body,"edited":false,"pinned":false}),
    ))
}

fn detected(dirs: &[PathBuf], project: &Path, names: &[&str]) -> bool {
    dirs.iter().take(64).any(|dir| {
        names.iter().any(|name| {
            dir.join(name).canonicalize().is_ok_and(|path| {
                !path.starts_with(project)
                    && path.metadata().is_ok_and(|m| {
                        m.is_file()
                            && m.mode() & 0o111 != 0
                            && m.mode() & 0o022 == 0
                            && (m.uid() == 0 || m.uid() == unsafe { libc::geteuid() })
                    })
            })
        })
    })
}

fn missing(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == ErrorKind::NotFound)
}

pub(super) fn discover(root: &File, path: &str, project: &str, rows: &Items) -> Scan {
    let mut result = Scan::default();
    let dirs = runner::directories();
    let guides = GUIDES
        .iter()
        .map(|&(rel, title)| (rel, title, &[] as &[&str]));
    for (rel, title, commands) in guides.chain(MANIFESTS.iter().copied()) {
        let kind = if commands.is_empty() { "guide" } else { "tool" };
        match read(root, rel, title, kind, project, rows) {
            Ok((key, item)) => {
                if !commands.is_empty() && item["hidden"] != true {
                    result
                        .tools
                        .insert(title.to_owned(), detected(&dirs, Path::new(path), commands));
                }
                result.items.insert(key, item);
            }
            Err(e) if missing(&e) => (),
            Err(_) => result.partial = true,
        }
    }
    for dir in [".agents/skills", ".agent-harness/skills"] {
        match open(root, dir, true) {
            Ok(_) => result.skills.push(dir.to_owned()),
            Err(e) if missing(&e) => (),
            Err(_) => result.partial = true,
        }
    }
    result
}

// Current chat only. Never fetch feedback drafts, logs, responses or prompts.
pub(super) fn history(db: &Connection, r: &Action) -> Result<Vec<Value>> {
    let mut history = Vec::new();
    let mut stmt=db.prepare(
        "SELECT id,json_extract(body,'$.title'),json_extract(body,'$.decision'),json_extract(body,'$.version')
         FROM board_cards WHERE project=? AND json_extract(body,'$.chat')=?
         AND json_extract(body,'$.status')='complete' AND json_extract(body,'$.decision') IN ('approve','reject')
         ORDER BY rowid DESC LIMIT 12")?;
    for row in stmt.query_map(params![r.project, r.chat], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
        ))
    })? {
        let (key, title, decision, version) = row?;
        if valid(&title, 512) && valid(&key, 100) {
            history.push(json!({"kind":"decision","id":key,"title":title,"decision":decision,"version":version}));
        }
    }
    let mut stmt = db.prepare(
        "SELECT seq,at FROM messages WHERE chat=? AND role='error' ORDER BY seq DESC LIMIT 8",
    )?;
    for row in stmt.query_map([&r.chat], |row| {
        Ok(json!({"kind":"failure","id":row.get::<_,i64>(0)?,"at":row.get::<_,i64>(1)?}))
    })? {
        history.push(row?);
    }
    Ok(history)
}

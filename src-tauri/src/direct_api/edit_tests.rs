//! A local substitute for the scheduler's fresh detached worktree.
use super::*;
use std::path::PathBuf;
const FILE: &str = "src/score.rs";

struct Workspace {
    _temp: tempfile::TempDir,
    root: PathBuf,
    tree: PathBuf,
    file: PathBuf,
}

impl Workspace {
    fn new() -> Result<Self> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let folder = root.join("worker");
        let tree = folder.join("tree");
        fs::create_dir_all(tree.join("src"))?;
        fs::create_dir(root.join("repo"))?;
        fs::write(root.join("repo/score.rs"), "original project")?;
        fs::write(tree.join("private.txt"), "unrelated project data")?;
        fs::write(tree.join(".git"), "gitdir: fixture\n")?;
        let work = json!({"folder":folder,"path":tree,"paths":[FILE],"base":{
            "repo":root.join("repo"),"branch":"sample","sha":"a".repeat(40),
            "instructions":"","dirty":[],"worktrees":""}});
        fs::write(folder.join("ownership.json"), serde_json::to_vec(&work)?)?;
        Ok(Self {
            _temp: tmp,
            root,
            file: tree.join(FILE),
            tree,
        })
    }
    fn capture(&self) -> Result<EditScope> {
        EditScope::capture(&self.tree, &[FILE.into()], "Increase the score")
    }
    fn multi(&self, files: &[&str]) -> Result<EditScope> {
        let path = self.root.join("worker/ownership.json");
        let mut manifest: Value = serde_json::from_slice(&fs::read(&path)?)?;
        manifest["paths"] = json!(files);
        fs::write(path, serde_json::to_vec(&manifest)?)?;
        let owned = files.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        EditScope::capture(
            &self.tree,
            &owned,
            "Increase the score and update its tests",
        )
    }
}

fn answer(io: &Fake, lane: &'static str, proposal: Value) {
    let model = ask(lane).model;
    io.list(model);
    let changes = if proposal.is_array() {
        proposal
    } else {
        json!([proposal])
    };
    let raw = json!({"changes":changes}).to_string();
    let reply = if lane == OPENAI {
        json!({"object":"response","model":model,"store":false,"tools":[],"service_tier":"default","reasoning":{"effort":"medium"},"status":"completed","output":[{"type":"message","status":"completed","role":"assistant","content":[{"type":"output_text","text":raw}]}],"usage":{"input_tokens":120,"output_tokens":50,"total_tokens":170}})
    } else {
        json!({"object":"chat.completion","model":model,"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":raw}}],"usage":{"prompt_tokens":120,"completion_tokens":50,"total_tokens":170}})
    };
    let mut reply = reply;
    if lane == OPENAI {
        reply["usage"]["input_tokens_details"] = json!({"cached_tokens":35});
        reply["usage"]["output_tokens_details"] = json!({"reasoning_tokens":10});
    } else {
        reply["usage"]["prompt_cache_hit_tokens"] = json!(35);
        reply["usage"]["prompt_cache_miss_tokens"] = json!(85);
    }
    io.answer(200, reply);
}

#[test]
fn a_single_paid_request_covers_only_the_checked_set_and_reverses_partial_writes() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
    let names = [FILE, "src/test.rs", "notes.md"];
    for locked in [false, true] {
        let w = Workspace::new()?;
        fs::write(&w.file, "before")?;
        let notes = w.tree.join(names[2]);
        fs::write(&notes, "notes before")?;
        let io = Fake::new();
        process(&w.root, grant(DEEPSEEK), &io)?;
        io.prompts.borrow_mut().clear();
        let scope = w.multi(&names)?;
        let files = names
            .iter()
            .map(|path| json!({"path":path,"content":format!("replacement {path}\n")}))
            .collect::<Vec<_>>();
        answer(&io, DEEPSEEK, json!(files));
        let req = Text {
            prompt: &scope.prompt,
            ..ask(DEEPSEEK)
        };
        let _held = if locked {
            Some(
                fs::File::options()
                    .read(true)
                    .share_mode(FILE_SHARE_READ)
                    .open(&notes)?,
            )
        } else {
            None
        };
        let result = edit::simulated(
            &w.root,
            req,
            &scope,
            &io,
            || Ok(()),
            || Ok(()),
            |_| Ok(()),
        );
        assert_eq!(io.calls.borrow().len(), 2);
        assert!(io.prompts.borrow()[0].contains("SHA-256"));
        for name in names {
            assert!(io.prompts.borrow()[0].contains(name));
            assert!(io.prompts.borrow()[2].contains(name));
        }
        if locked {
            assert!(result.err().unwrap().to_string().contains("reversed"));
            assert_eq!(fs::read_to_string(&w.file)?, "before");
            assert!(!w.tree.join(names[1]).exists());
            assert_eq!(fs::read_to_string(&notes)?, "notes before");
        } else {
            result?;
            for name in names {
                assert_eq!(
                    fs::read_to_string(w.tree.join(name))?,
                    format!("replacement {name}\n")
                );
            }
        }
        assert_eq!(
            fs::read_to_string(w.root.join("repo/score.rs"))?,
            "original project"
        );
    }
    Ok(())
}

#[test]
fn multi_file_scopes_reject_aliases_oversize_input_and_reordered_or_incomplete_changes()
-> Result<()> {
    let w = Workspace::new()?;
    assert!(w.multi(&[FILE, "src/SCORE.rs"]).is_err());
    assert!(w.multi(&[FILE, "a.rs", "b.rs", "c.rs"]).is_err());
    fs::write(&w.file, "x".repeat(4200))?;
    fs::write(w.tree.join("a.rs"), "a".repeat(4000))?;
    assert!(w.multi(&[FILE, "a.rs"]).is_err());
    fs::write(&w.file, "first")?;
    let scope = w.multi(&[FILE, "a.rs"])?;
    let io = Fake::new();
    process(&w.root, grant(OPENAI), &io)?;
    for files in [
        vec![FILE],
        vec!["a.rs", FILE],
        vec![FILE, FILE],
        vec![FILE, "a.rs", "other.rs"],
    ] {
        let changes = files
            .iter()
            .map(|path| json!({"path":path,"content":"new text"}))
            .collect::<Vec<_>>();
        answer(&io, OPENAI, json!(changes));
        let req = Text {
            prompt: &scope.prompt,
            ..ask(OPENAI)
        };
        assert!(
            edit::simulated(
                &w.root,
                req,
                &scope,
                &io,
                || Ok(()),
                || panic!("unexpected write"),
                |_| Ok(())
            )
            .is_err()
        );
    }
    assert_eq!(fs::read_to_string(&w.file)?, "first");
    Ok(())
}

#[test]
fn retained_checkpoint_binds_file_presence_identity_and_approved_total_bytes() -> Result<()> {
    let w = Workspace::new()?;
    drop(w.multi(&[FILE, "src/test.rs"])?);
    let manifest = w.root.join("worker/ownership.json");
    let mut tree: crate::integration::WorkerTree = serde_json::from_slice(&fs::read(&manifest)?)?;
    let original = EditScope::checkpoint(&tree)?;
    assert_eq!(original, EditScope::checkpoint(&tree)?);
    fs::write(&w.file, "a".repeat(12000))?;
    let receipt = EditScope::checkpoint(&tree)?;
    assert_ne!(receipt, original);
    assert!(!receipt.contains("sample"));
    fs::write(w.tree.join("src/test.rs"), "b".repeat(4400))?;
    assert!(EditScope::checkpoint(&tree).is_err());
    fs::write(w.tree.join("src/test.rs"), "test")?;
    assert_ne!(receipt, EditScope::checkpoint(&tree)?);
    tree.paths[1] = "src/SCORE.rs".into();
    fs::write(manifest, serde_json::to_vec(&tree)?)?;
    assert!(EditScope::checkpoint(&tree).is_err());
    Ok(())
}

#[test]
fn complete_review_is_local_and_never_substitutes_for_final_consent() -> Result<()> {
    let w = Workspace::new()?;
    fs::write(&w.file, "unchanged\nold line\nunchanged ending\n")?;
    let io = Fake::new();
    process(&w.root, grant(DEEPSEEK), &io)?;
    io.review.set(true);
    io.prompts.borrow_mut().clear();
    let scope = w.capture()?;
    let proposed = format!(
        "unchanged\n{}\nlast changed line\nunchanged ending\n",
        "middle\n".repeat(25)
    );
    answer(&io, DEEPSEEK, json!({"path":FILE,"content":proposed}));
    let req = Text {
        prompt: &scope.prompt,
        ..ask(DEEPSEEK)
    };
    edit::simulated(
        &w.root,
        req,
        &scope,
        &io,
        || Ok(()),
        || {
            let prompts = io.prompts.borrow();
            assert!(prompts.last().unwrap().contains("Stage all"));
            assert!(prompts.len() >= 5);
            let review = prompts[2..prompts.len() - 1].join("");
            assert!(review.contains("old line") && review.contains("last changed line"));
            assert!(!review.contains("unchanged ending"));
            assert_eq!(io.calls.borrow().len(), 2);
            assert_eq!(
                fs::read_to_string(&w.file)?,
                "unchanged\nold line\nunchanged ending\n"
            );
            Ok(())
        },
        |_| Ok(()),
    )?;
    assert_eq!(fs::read_to_string(w.file)?, proposed);
    Ok(())
}

#[test]
fn isolated_existing_and_new_files_only_with_approval() -> Result<()> {
    for lane in [OPENAI, DEEPSEEK] {
        let w = Workspace::new()?;
        if lane == OPENAI {
            fs::write(&w.file, "\u{feff}fn score() -> i32 { 1 }\r\n")?;
        }
        let io = Fake::new();
        process(&w.root, grant(lane), &io)?;
        io.prompts.borrow_mut().clear();
        let scope = w.capture()?;
        assert!(!scope.prompt.contains("unrelated project data"));
        assert!(!scope.prompt.contains(&*w.root.to_string_lossy()));
        let contents = "fn score() -> i32 { 2 }\n";
        answer(&io, lane, json!({"path":FILE,"content":contents}));
        let req = Text {
            prompt: &scope.prompt,
            ..ask(lane)
        };
        let reply = edit::simulated(
            &w.root,
            req,
            &scope,
            &io,
            || {
                assert_eq!(io.calls.borrow().len(), 1);
                Ok(())
            },
            || {
                assert_eq!(io.calls.borrow().len(), 2);
                Ok(())
            },
            |usage| {
                assert_eq!(usage["input_tokens"], 120);
                assert_eq!(usage["output_tokens"], 50);
                assert_eq!(usage["cached_input_tokens"], 35);
                assert_eq!(usage["reasoning_output_tokens"].as_i64(), (lane == OPENAI).then_some(10));
                assert_eq!(io.prompts.borrow().len(), 2);
                Ok(())
            },
        )?;
        assert_eq!(io.prompts.borrow().len(), 3);
        assert!(io.prompts.borrow()[0].contains(FILE));
        assert!(io.prompts.borrow()[0].contains("Increase the score"));
        assert!(io.prompts.borrow()[1].contains("paid"));
        assert!(io.prompts.borrow()[2].contains("isolated"));
        assert_eq!(reply.output_tokens, 50);
        assert!(!reply.text.contains("fn score"));
        assert_eq!(
            fs::read_to_string(&w.file)?,
            if lane == OPENAI {
                "\u{feff}fn score() -> i32 { 2 }\r\n"
            } else {
                contents
            }
        );
        assert_eq!(
            fs::read_to_string(w.root.join("repo/score.rs"))?,
            "original project"
        );
    }
    Ok(())
}

#[test]
fn assignments_reject_links_sensitive_content_and_extra_context() -> Result<()> {
    let w = Workspace::new()?;
    for path in [
        "src",
        "src/*.rs",
        "../file.rs",
        "src/.env",
        "src/agents.md",
        "src/build.rs",
        "scripts/setup.py",
        "src/secret.rs",
        "src/logo.png",
        "src/COM1.rs",
        "src/a.rs:other",
        "src/b.config.ts",
        "src/../b.rs",
    ] {
        assert!(!can_edit_path(path), "{path}");
    }
    assert!(EditScope::capture(&w.tree, &[FILE.into(), "another.rs".into()], "work").is_err());
    assert!(EditScope::capture(&w.tree, &["another.rs".into()], "work").is_err());
    assert!(EditScope::capture(&w.tree, &[FILE.into()], "api_key = 'fixture_credential'").is_err());
    fs::hard_link(w.root.join("repo/score.rs"), &w.file)?;
    assert!(w.capture().is_err());
    fs::remove_file(&w.file)?;
    for bytes in [
        vec![0xff],
        vec![0; 100],
        vec![b'a'; 8193],
        b"password = 'test value'".to_vec(),
    ] {
        fs::write(&w.file, bytes)?;
        assert!(w.capture().is_err());
    }
    Ok(())
}

#[test]
fn no_write_after_substitution_rejection_stale_content_or_lost_grant() -> Result<()> {
    for case in [
        "substitute",
        "command",
        "credential",
        "decline",
        "race",
        "cancel",
        "changed-prompt",
        "stale-before-send",
    ] {
        let w = Workspace::new()?;
        fs::write(&w.file, "first")?;
        let io = Fake::new();
        process(&w.root, grant(DEEPSEEK), &io)?;
        let mut scope = w.capture()?;
        if case == "changed-prompt" {
            scope.prompt.push_str("private context");
        }
        let mut proposal = json!({"path":FILE,"content":"second"});
        match case {
            "substitute" => proposal["path"] = json!("src/other.rs"),
            "command" => proposal["command"] = json!("extra"),
            "credential" => proposal["content"] = json!("password = 'test value'"),
            _ => (),
        }
        answer(&io, DEEPSEEK, proposal);
        let req = Text {
            prompt: &scope.prompt,
            ..ask(DEEPSEEK)
        };
        let measured = Cell::new(None);
        let result = edit::simulated(
            &w.root,
            req,
            &scope,
            &io,
            || {
                if case == "decline" {
                    io.accept.set(false);
                }
                if case == "stale-before-send" {
                    fs::write(&w.file, "third")?;
                }
                Ok(())
            },
            || {
                if case == "cancel" {
                    bail!("revoked")
                }
                if case == "race" {
                    fs::write(&w.file, "third")?;
                }
                Ok(())
            },
            |usage| {
                measured.set(Some((usage["input_tokens"].as_i64(), usage["output_tokens"].as_i64(), usage["cached_input_tokens"].as_i64())));
                Ok(())
            },
        );
        assert!(result.is_err(), "{case}");
        if matches!(
            case,
            "substitute" | "command" | "decline" | "race" | "cancel"
        ) {
            assert_eq!(measured.get(), Some((Some(120), Some(50), Some(35))));
        }
        if case == "changed-prompt" {
            assert!(io.calls.borrow().is_empty());
        }
        if case == "stale-before-send" {
            assert_eq!(io.calls.borrow().len(), 1);
        }
        assert_eq!(
            fs::read_to_string(&w.file)?,
            if matches!(case, "race" | "stale-before-send") {
                "third"
            } else {
                "first"
            }
        );
        assert!(!w.tree.join("src/other.rs").exists());
    }
    Ok(())
}

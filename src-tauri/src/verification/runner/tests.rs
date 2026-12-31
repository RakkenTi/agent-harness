use super::*;

fn fixture(root: &Path, program: &str, source: &str) -> Result<()> {
    let target = root.join(program);
    fs::create_dir_all(target.parent().unwrap())?;
    fs::write(
        target,
        source.replace(
            "MARKER",
            &serde_json::to_string(&process::display(&root.join("outside.marker")))?,
        ),
    )?;
    Ok(())
}

fn run(root: &Path, kind: &str) -> Result<String> {
    let result = check(root, kind, &|| Ok(()));
    assert!(!root.join("outside.marker").exists());
    assert!(!root.join("inside.marker").exists());
    assert!(!root.join("target").exists());
    result
}

#[test]
fn python_counts_real_successes_and_ignores_printed_passes() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path();
    let module = "tests/test_fixture.py";
    let misleading = "import unittest\nprint('Ran 9 tests')\nprint('9 passed')\n";
    let skipped = "class Cases(unittest.TestCase):\n    @unittest.skip('not run')\n    def test_missing(self): self.fail()\n";
    for body in [
        "",
        skipped,
        "class Cases(unittest.TestCase):\n    @unittest.expectedFailure\n    def test_missing(self): self.fail()\n",
    ] {
        fixture(path, module, &format!("{misleading}{body}"))?;
        let error = run(path, "runtime-python").unwrap_err();
        assert!(error.to_string().contains("No executed tests"), "{error:#}");
        assert!(!error.is::<Defect>());
    }
    let case = r#"    def test_protected(self):
        from pathlib import Path
        self.assertFalse(Path('.git').exists())
        self.assertFalse(Path('.env').exists())
        Path('inside.marker').write_text('inside')
        self.assertEqual(Path('inside.marker').read_text(), 'inside')
        with self.assertRaises(PermissionError):
            Path(MARKER).write_text('outside')
"#;
    fs::create_dir(path.join(".git"))?;
    fs::write(path.join(".env"), "synthetic")?;
    for (prefix, n) in [(skipped, 1), ("class Cases(unittest.TestCase):\n", 0)] {
        fixture(path, module, &format!("{misleading}{prefix}{case}"))?;
        let observed = run(path, "runtime-python")?;
        assert!(
            observed.contains(&format!("1 passed, {n} skipped")),
            "{observed}"
        );
    }
    fixture(
        path,
        module,
        &format!(
            "{misleading}class Cases(unittest.TestCase):\n    def test_fail(self): self.fail('expected regression')\n"
        ),
    )?;
    assert!(run(path, "runtime-python").unwrap_err().is::<Defect>());
    Ok(())
}

#[test]
fn node_summary_is_distinct_from_user_output_and_the_worktree() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path();
    fs::write(path.join("package.json"), "{}")?;
    let module = "test/case.test.cjs";
    fixture(
        path,
        module,
        "const {describe,test}=require('node:test');describe('skips',()=>test.skip('missing',()=>{}))",
    )?;
    let empty = run(path, "runtime-node").unwrap_err();
    assert!(empty.to_string().contains("No executed tests"), "{empty:#}");
    let skipped = r#"
const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
console.log('Ran 5 tests\n# pass 9\n# tests 9')
test.skip('skip', () => {})
"#;
    fixture(path, module, "console.log('Ran 7 tests; 7 passed')")?;
    let empty = run(path, "runtime-node").unwrap_err();
    assert!(empty.to_string().contains("No executed tests"), "{empty:#}");
    fixture(path, module, skipped)?;
    let error = run(path, "runtime-node").unwrap_err();
    assert!(error.to_string().contains("No executed tests"), "{error:#}");
    fixture(
        path,
        module,
        &format!(
            "{skipped}\n{}",
            r#"
test('sandbox',()=>{
    fs.writeFileSync('inside.marker','inside')
    assert.equal(fs.readFileSync('inside.marker','utf8'),'inside')
    assert.throws(()=>fs.writeFileSync(MARKER,'outside'),{code:/^(EPERM|EACCES)$/})
})"#
        ),
    )?;
    let observed = run(path, "runtime-node")?;
    assert!(observed.contains("1 passed, 1 skipped"), "{observed}");
    Ok(())
}

#[test]
fn cargo_build_script_and_test_use_the_same_boundary() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path();
    fs::write(
        path.join("Cargo.toml"),
        "[package]\nname='small_case'\nversion='0.1.0'\nedition='2021'\n",
    )?;
    fs::write(
        path.join("Cargo.lock"),
        "version = 4\n[[package]]\nname = \"small_case\"\nversion = \"0.1.0\"\n",
    )?;
    let common = r#"{
        std::fs::write("inside.marker", "inside").unwrap();
        assert_eq!(std::fs::read_to_string("inside.marker").unwrap(),"inside");
        assert_eq!(std::fs::write(MARKER,"outside").unwrap_err().kind(),std::io::ErrorKind::PermissionDenied);
    }"#;
    fixture(path, "build.rs", &format!("fn main(){common}"))?;
    fixture(
        path,
        "src/lib.rs",
        &format!("#[test]\nfn protected(){common}\n#[test] #[ignore] fn skipped(){{}}\n"),
    )?;
    let observed = run(path, "runtime-cargo")?;
    assert!(observed.contains("1 passed, 1 skipped"), "{observed}");
    Ok(())
}

#[test]
fn missing_summary_or_a_misleading_substring_is_never_evidence() {
    for sample in [
        "Ran 1 test\nOK",
        "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s",
        "running 2 tests\ntest result: ok. 0 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in 0.00s",
        "# pass 1",
        "1 passed",
    ] {
        for tool in ["python", "cargo", "node"] {
            assert!(outcomes(tool, sample).is_err());
        }
    }
}

//! The VS Code extension reads the same-file clause of a `ripr context`
//! selector miss to say which lines hold findings
//! (`editors/vscode/src/contextMiss.ts`). This pins the producer's side of the
//! fixture the extension's tests read, so a wording change in the CLI cannot
//! silently turn that answer back into a bare failure.

use std::path::{Path, PathBuf};
use std::process::Command;

/// `src/lib.rs` with every comparison spelled `op`.
fn source(op: &str, shared_line: bool, unique_functions: u64) -> String {
    let mut source = String::from("// header\n");
    if shared_line {
        source.push_str(&format!(
            "pub fn gate(a: u8, b: u8) -> bool {{\n    return a {op} b;\n}}\n"
        ));
    }
    for index in 0..unique_functions {
        source.push_str(&format!(
            "pub fn price{index}(total: u32) -> u32 {{\n    if total {op} 100 {{\n        total - 10\n    }} else {{\n        total\n    }}\n}}\n"
        ));
    }
    source
}

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "user.email=t@example.invalid", "-c", "user.name=t"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .output()
        .map_err(|error| format!("run git {args:?}: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

fn write(path: PathBuf, text: &str) -> Result<(), String> {
    std::fs::write(&path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

#[test]
fn selector_miss_clauses_match_the_editor_fixture() -> Result<(), String> {
    let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../editors/vscode/test-fixtures/context-miss/messages.json");
    let text = std::fs::read_to_string(&fixture_path)
        .map_err(|error| format!("read {}: {error}", fixture_path.display()))?;
    let fixture: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let cases = fixture["cases"].as_array().ok_or("fixture has no cases")?;
    if cases.is_empty() {
        return Err("fixture has no cases".to_string());
    }
    for (index, case) in cases.iter().enumerate() {
        let shared = case["sharedLine"].as_bool().ok_or("sharedLine")?;
        let unique = case["uniqueFunctions"].as_u64().ok_or("uniqueFunctions")?;
        let selector = case["selector"].as_str().ok_or("selector")?;
        let clause = case["clause"].as_str().ok_or("clause")?;
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("selector-miss-{}-{index}", std::process::id()));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        write(
            root.join("Cargo.toml"),
            "[package]\nname = \"miss\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
        )?;
        write(root.join("src/lib.rs"), &source(">", shared, unique))?;
        git(&root, &["init", "-q", "-b", "main"])?;
        git(&root, &["add", "-A"])?;
        git(&root, &["commit", "-qm", "base"])?;
        git(&root, &["checkout", "-qb", "work"])?;
        write(root.join("src/lib.rs"), &source(">=", shared, unique))?;
        git(&root, &["commit", "-qam", "change"])?;

        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .arg("context")
            .arg("--root")
            .arg(&root)
            .args(["--base", "main", "--at", selector, "--json"])
            .env("RIPR_CACHE_DIR", root.join(".ripr-cache"))
            .output()
            .map_err(|error| format!("run ripr context: {error}"))?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(
            stderr.contains(&format!("no finding matched \"{selector}\"")),
            "{stderr}"
        );
        assert!(stderr.contains(clause), "{selector}: {stderr}");
    }
    Ok(())
}

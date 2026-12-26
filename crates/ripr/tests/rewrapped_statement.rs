//! RIPR-SPEC-0348 Rule 6 (#20250): an edit that also re-wraps its statement
//! reports what the same edit reports when the statement was already
//! wrapped. Each case is a real Git commit pair read through
//! `check_workspace`.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
        ])
        .args(args)
        .output()
        .map_err(|error| format!("git {args:?} did not start: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// Line, probe family, class and expression of every finding for the commit
/// that turns `before` into `after`, with `test` as the crate's one test.
fn findings(before: &str, after: &str, test: &str) -> Result<Vec<String>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-rewrapped-statement-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    let root = &repo.root;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    // `create_dir` refuses a path that already exists, so a directory or
    // link someone else placed under the shared temp dir is never written.
    std::fs::create_dir_all(std::env::temp_dir()).map_err(|error| error.to_string())?;
    std::fs::create_dir(root).map_err(|error| format!("create {}: {error}", root.display()))?;
    for directory in ["src", "tests"] {
        std::fs::create_dir(root.join(directory)).map_err(|error| error.to_string())?;
    }
    write(
        "Cargo.toml",
        "[package]\nname = \"rewrapped\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", before)?;
    write("tests/t.rs", &format!("use rewrapped::*;\n\n{test}"))?;
    git(root, &["init", "-q"])?;
    git(root, &["config", "core.autocrlf", "false"])?;
    git(root, &["add", "."])?;
    git(root, &["commit", "-q", "-m", "before"])?;
    write("src/lib.rs", after)?;
    git(root, &["commit", "-q", "-a", "-m", "after"])?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: Some("HEAD~1".to_string()),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let mut found = output
        .findings
        .iter()
        .map(|finding| {
            format!(
                "{} {} {} {}",
                finding.probe.location.line,
                finding.probe.family.as_str(),
                finding.class.as_str(),
                finding.probe.expression
            )
        })
        .collect::<Vec<_>>();
    found.sort();
    Ok(found)
}

/// `squash` with its chain on one line, and the same chain wrapped.
const JOINED: &str = "\
pub fn squash(a: &str) -> String {
    let out: String = a.chars().filter(|x| !x.is_whitespace()).collect();
    out
}
";
const WRAPPED: &str = "\
pub fn squash(a: &str) -> String {
    let out: String = a
        .chars()
        .filter(|x| !x.is_whitespace())
        .collect();
    out
}
";
const TEST: &str = "\
#[test]
fn squashes() {
    assert_eq!(squash(\"A b\"), \"ab\");
}
";

#[test]
fn a_rewrapped_edit_reports_what_the_already_wrapped_edit_reports() -> Result<(), String> {
    let added = WRAPPED.replace(
        "        .collect();",
        "        .flat_map(char::to_lowercase)\n        .collect();",
    );
    let from_joined = findings(JOINED, &added, TEST)?;
    assert_eq!(from_joined, findings(WRAPPED, &added, TEST)?);
    assert!(
        matches!(from_joined.as_slice(), [only] if only.contains(".flat_map(char::to_lowercase)")),
        "{from_joined:?}"
    );

    // Two statements, each with one call added: one finding each.
    let twice = |chain: &str| {
        format!(
            "pub fn both(a: &str, b: &str) -> usize {{\n    let a: String = a{chain};\n    let b: String = b{chain};\n    a.len() + b.len()\n}}\n"
        )
    };
    let two = findings(
        &twice(".chars().filter(|x| !x.is_whitespace()).collect()"),
        &twice(
            "\n        .chars()\n        .filter(|x| !x.is_whitespace())\n        .flat_map(char::to_lowercase)\n        .collect()",
        ),
        "#[test]\nfn counts() {\n    assert_eq!(both(\"a b\", \"c\"), 3);\n}\n",
    )?;
    assert_eq!(two.len(), 2, "{two:?}");
    assert!(two.iter().all(|one| one.contains(".flat_map(")), "{two:?}");
    Ok(())
}

#[test]
fn a_rewrapped_edit_keeps_a_finding() -> Result<(), String> {
    let edits = [
        // A call removed while the chain is split, and while it is joined.
        (
            JOINED.replace("a.chars()", "a.trim().chars()"),
            WRAPPED.to_string(),
        ),
        (
            WRAPPED.replace("        .chars()", "        .chars()\n        .rev()"),
            JOINED.to_string(),
        ),
        // An operand edited, dropped or added in a re-wrapped condition.
        (
            JOINED.replace("!x.is_whitespace()", "*x > 'a'"),
            WRAPPED.replace("!x.is_whitespace()", "*x >= 'a'"),
        ),
        (
            "pub fn squash(a: &str) -> String {\n    if a.len() > 3 { return String::new(); }\n    a.to_string()\n}\n".to_string(),
            "pub fn squash(a: &str) -> String {\n    if a.len() > 3\n        && a.len() < 9\n    {\n        return String::new();\n    }\n    a.to_string()\n}\n".to_string(),
        ),
        (
            "pub fn squash(a: &str) -> String {\n    if a.len() > 3 && a.len() < 9 { return String::new(); }\n    a.to_string()\n}\n".to_string(),
            "pub fn squash(a: &str) -> String {\n    if a.len() > 3 {\n        return String::new();\n    }\n    a.to_string()\n}\n".to_string(),
        ),
        // Only the closing line changes.
        (
            "pub fn squash(a: &str) -> Option<String> {\n    let out = a.strip_prefix('x').map(str::to_string);\n    out\n}\n".to_string(),
            "pub fn squash(a: &str) -> Option<String> {\n    let out = Some(\n        a.strip_prefix('x').map(str::to_string)?,\n    );\n    out\n}\n".to_string(),
        ),
        // The changed tokens sit on a line that seeds nothing by itself.
        (
            "pub fn squash(a: &str) -> String {\n    let mut n = String::new();\n    if a.is_empty() { n.push('a'); } { n.push('b'); }\n    n\n}\n".to_string(),
            "pub fn squash(a: &str) -> String {\n    let mut n = String::new();\n    if a.is_empty() {\n        n.push('a');\n    } else {\n        n.push('b');\n    }\n    n\n}\n".to_string(),
        ),
        (
            "pub fn squash(a: &str) -> String {\n    let mut n = String::new();\n    n.push_str(a);\n    n\n}\n".to_string(),
            "pub fn squash(a: &str) -> String {\n    let mut n = String::new();\n    #[cfg(any())]\n    n.push_str(\n        a,\n    );\n    n\n}\n".to_string(),
        ),
    ];
    for (before, after) in edits {
        assert_ne!(before, after);
        let found = findings(&before, &after, TEST)?;
        assert!(!found.is_empty(), "no finding for:\n{after}");
    }
    // A call removed while its chain is split: the removed call is named, not
    // only a neighbour that did not change.
    let count = |chain: &str| {
        format!("pub fn squash(v: &[i32]) -> usize {{\n    let n = v{chain};\n    n\n}}\n")
    };
    let removed = findings(
        &count(".iter().filter(|x| **x > 0).map(|x| x + 1).count()"),
        &count("\n        .iter()\n        .filter(|x| **x > 0)\n        .count()"),
        "#[test]\nfn t() {\n    assert_eq!(squash(&[3, -1, 2]), 2);\n}\n",
    )?;
    assert!(
        removed.iter().any(|one| one.contains(" weakly_exposed ")),
        "{removed:?}"
    );
    // The old line holds two statements and only the second changed: its weak
    // finding stays beside the new line's.
    let shared = findings(
        "pub fn g(a: i32) -> i32 { a }\npub fn f(a: i32, b: i32) -> Result<i32, ()> {\n    let n = g(a); Ok(n - b)\n}\n",
        "pub fn g(a: i32) -> i32 { a }\npub fn f(a: i32, b: i32) -> Result<i32, ()> {\n    let n = g(a);\n    Ok(n + b)\n}\n",
        "#[test]\nfn t() {\n    assert_eq!(f(1, 2), Ok(3));\n}\n",
    )?;
    assert!(
        shared.iter().any(|one| !one.contains(" exposed ")),
        "{shared:?}"
    );
    // A comparison the edit did not touch is not credited on its own when
    // the condition gained an operand no test decides.
    let gained = findings(
        "pub fn f(a: i32, b: i32) -> i32 {\n    if a > b { return 1; }\n    0\n}\n",
        "pub fn f(a: i32, b: i32) -> i32 {\n    if a > b\n        && a > 10\n    {\n        return 1;\n    }\n    0\n}\n",
        "#[test]\nfn t() {\n    assert_eq!(f(3, 3), 0);\n    assert_eq!(f(12, 3), 1);\n}\n",
    )?;
    assert!(
        gained.iter().all(|one| !one.contains(" exposed ")) && !gained.is_empty(),
        "{gained:?}"
    );
    Ok(())
}

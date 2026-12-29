//! The PR summary comment row of a Python or TypeScript gap-ledger repair
//! card (#20338): the changed code as written, and the record's missing check.
//! Every step runs the real binary through `reports ci-packet`.

#![cfg(all(feature = "lang-python", feature = "lang-typescript"))]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(root: &Path, mut command: Command) -> Result<String, String> {
    let output = command
        .current_dir(root)
        .output()
        .map_err(|error| format!("{command:?}: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(format!(
            "{command:?}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    command
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args);
    run(root, command)
}

fn ripr(root: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
    command
        .args(args)
        .env_remove("GITHUB_EVENT_PATH")
        .env_remove("GITHUB_STEP_SUMMARY")
        .env("GITHUB_EVENT_NAME", "pull_request")
        .env("GITHUB_BASE_REF", "main")
        .env("RIPR_UPLOAD_SARIF", "false")
        .env("RIPR_GATE_MODE", "");
    run(root, command)
}

fn write(root: &Path, files: &[(&str, &str)]) -> Result<(), String> {
    for (relative, contents) in files {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, contents).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The table rows of the summary comment for a change to `file`.
fn comment_rows(
    base: &[(&str, &str)],
    file: &str,
    before: &str,
    after: &str,
) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ledger-row-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let repo = Repo(root);
    let root = &repo.0;
    git(root, &["init", "-q", "-b", "main"])?;
    write(root, &[(".gitignore", "target/\n"), (file, before)])?;
    write(root, base)?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "base"])?;
    git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"])?;
    git(root, &["checkout", "-q", "-b", "pr"])?;
    write(root, &[(file, after)])?;
    git(root, &["commit", "-q", "-a", "-m", "change"])?;

    ripr(root, &["reports", "ci-packet", "--root", "."])?;
    write(root, &[("target/comments-api.json", "[[]]")])?;
    let head = git(root, &["rev-parse", "HEAD"])?;
    ripr(
        root,
        &[
            "pr-comments",
            "summary",
            "--root",
            ".",
            "--raw",
            "target/comments-api.json",
            "--pull-request",
            "1",
            "--head-sha",
            head.trim(),
            "--run-url",
            "https://example.invalid/run",
        ],
    )?;
    let text =
        std::fs::read_to_string(root.join("target/ripr/review/summary/summary-request.json"))
            .map_err(|error| error.to_string())?;
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let body = value["body"].as_str().ok_or("no comment body")?;
    Ok(body
        .lines()
        .filter(|line| line.starts_with("| `"))
        .map(str::to_string)
        .collect())
}

fn python_rows(before: &str, after: &str) -> Result<Vec<String>, String> {
    comment_rows(
        &[
            (
                "pyproject.toml",
                "[project]\nname = \"shop\"\nversion = \"0\"\n",
            ),
            ("src/shop/__init__.py", ""),
            (
                "tests/test_pricing.py",
                "from shop.pricing import fee\n\n\ndef test_fee():\n    assert fee(500) == 1000\n",
            ),
        ],
        "src/shop/pricing.py",
        before,
        after,
    )
}

fn python_fee(condition: &str) -> String {
    format!(
        "def fee(amount, tag=\"\"):\n    if {condition}:\n        return amount * 2\n    return 1\n"
    )
}

#[test]
fn a_python_card_row_quotes_the_changed_line_and_names_the_missing_check() -> Result<(), String> {
    let rows = python_rows(&python_fee("amount > 100"), &python_fee("amount >= 100"))?;
    assert_eq!(
        rows,
        ["| `src/shop/pricing.py:2` | `if amount >= 100:` in `fee` | `amount == 100` |"]
    );
    Ok(())
}

/// Pipes, backticks, a mention, an issue number and HTML in the source stay
/// inside one code span in one cell.
#[test]
fn markdown_in_the_changed_line_stays_inert_in_its_cell() -> Result<(), String> {
    let tail = " and tag != \"a|b `c` @octocat #1 <b>\"";
    let rows = python_rows(
        &python_fee(&format!("amount > 100{tail}")),
        &python_fee(&format!("amount >= 100{tail}")),
    )?;
    // Only the changed-line cell is under test: how the missing check of an
    // `and` condition is worded belongs to the Python classifier.
    let cell = concat!(
        "| `src/shop/pricing.py:2` | ",
        "``if amount >= 100 and tag != \"a\\|b `c` @\u{200b}octocat #1 <b>\":`` in `fee` | `"
    );
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].starts_with(cell), "{rows:?}");
    Ok(())
}

#[test]
fn a_typescript_card_row_quotes_the_changed_line_and_names_the_missing_check() -> Result<(), String>
{
    let source = |comparison: &str| {
        format!(
            "export function fee(amount: number): number {{\n  if (amount {comparison} 100) {{\n    return amount * 2;\n  }}\n  return 1;\n}}\n"
        )
    };
    let rows = comment_rows(
        &[
            (
                "package.json",
                "{\"name\":\"p\",\"version\":\"0.0.0\",\"devDependencies\":{\"vitest\":\"1.0.0\"}}\n",
            ),
            (
                "tests/pricing.test.ts",
                "import { expect, test } from \"vitest\";\nimport { fee } from \"../src/pricing\";\n\ntest(\"fee\", () => {\n  expect(fee(500)).toBe(1000);\n});\n",
            ),
        ],
        "src/pricing.ts",
        &source(">"),
        &source(">="),
    )?;
    assert_eq!(
        rows,
        ["| `src/pricing.ts:2` | `if (amount >= 100) {` in `fee` | `amount == 100` |"]
    );
    Ok(())
}

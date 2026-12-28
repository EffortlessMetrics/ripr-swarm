//! Preview-language changed-line rows in the job summary, the PR summary
//! comment and the annotation (#20330, #20331).
//!
//! An `exposed` change is not counted for manual review, and a counted row
//! names its class, changed line and possible miss. Every step runs the real
//! binary through `reports ci-packet`.

#![cfg(all(feature = "lang-python", feature = "lang-typescript"))]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const LABEL: &str = "Changed-line findings requiring manual review";
const PYTHON_BEFORE: &str = "def is_big(n):\n    return n > 10\n";
const PYTHON_AFTER: &str = "def is_big(n):\n    return n >= 10\n";
const PYTHON_BOUNDARY_TEST: &str = "from pkg.m import is_big\n\n\ndef test_big():\n    assert is_big(11) == True\n    assert is_big(10) == True\n    assert is_big(9) == False\n";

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
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() {
        Ok(stdout)
    } else {
        Err(format!(
            "{command:?}: {stdout}{}",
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

/// What a pull request reader sees: the annotation notices, the job summary
/// and the summary comment request body, if one is written.
struct Surfaces {
    annotations: String,
    summary: String,
    comment: Option<String>,
}

fn surfaces(base: &[(&str, &str)], change: &[(&str, &str)]) -> Result<Surfaces, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-preview-rows-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let repo = Repo(root);
    let root = &repo.0;
    git(root, &["init", "-q", "-b", "main"])?;
    write(root, &[(".gitignore", "target/\n")])?;
    write(root, base)?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "base"])?;
    git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"])?;
    git(root, &["checkout", "-q", "-b", "pr"])?;
    write(root, change)?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "change"])?;
    let head = git(root, &["rev-parse", "HEAD"])?.trim().to_string();

    let annotations = ripr(root, &["reports", "ci-packet", "--root", "."])?;
    write(root, &[("target/comments-api.json", "[[]]")])?;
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
            &head,
            "--run-url",
            "https://example.invalid/run",
        ],
    )?;
    let summary = ripr(root, &["reports", "ci-summary", "--root", "."])?;
    let request = root.join("target/ripr/review/summary/summary-request.json");
    let comment = if request.exists() {
        let text = std::fs::read_to_string(request).map_err(|error| error.to_string())?;
        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|error| error.to_string())?;
        Some(value["body"].as_str().ok_or("no comment body")?.to_string())
    } else {
        None
    };
    Ok(Surfaces {
        annotations,
        summary,
        comment,
    })
}

fn guidance_notices(annotations: &str) -> Vec<&str> {
    annotations
        .lines()
        .filter(|line| line.contains("title=RIPR targeted test guidance::"))
        .collect()
}

#[test]
fn an_exposed_python_change_is_not_counted_for_manual_review() -> Result<(), String> {
    let seen = surfaces(
        &[
            (
                "pyproject.toml",
                "[project]\nname = \"pkg\"\nversion = \"0\"\n",
            ),
            ("pkg/__init__.py", ""),
            ("pkg/m.py", PYTHON_BEFORE),
            ("tests/test_m.py", "from pkg.m import is_big\n"),
        ],
        &[
            ("pkg/m.py", PYTHON_AFTER),
            ("tests/test_m.py", PYTHON_BOUNDARY_TEST),
        ],
    )?;
    assert_eq!(guidance_notices(&seen.annotations), Vec::<&str>::new());
    assert!(!seen.summary.contains(LABEL), "{}", seen.summary);
    assert_eq!(seen.comment, None);
    Ok(())
}

/// The control: beside an `exposed` change, an unreached one is still counted,
/// is the row named first, and says what may be missed.
#[test]
fn an_unreached_python_change_is_counted_and_named() -> Result<(), String> {
    let other_before = "def scale(n):\n    return n > 3\n";
    let other_after = "def scale(n):\n    return n >= 3\n";
    let seen = surfaces(
        &[
            (
                "pyproject.toml",
                "[project]\nname = \"pkg\"\nversion = \"0\"\n",
            ),
            ("pkg/__init__.py", ""),
            ("pkg/m.py", PYTHON_BEFORE),
            ("pkg/a.py", other_before),
            ("tests/test_m.py", "from pkg.m import is_big\n"),
        ],
        &[
            ("pkg/m.py", PYTHON_AFTER),
            ("pkg/a.py", other_after),
            ("tests/test_m.py", PYTHON_BOUNDARY_TEST),
        ],
    )?;
    let row = "no_static_path in scale: ";
    let comment = seen.comment.ok_or("no summary comment")?;
    assert!(
        comment.contains(&format!("{LABEL}: 1. First: `pkg/a.py:2`")),
        "{comment}"
    );
    for surface in [&comment, &seen.summary] {
        assert!(surface.contains(row), "{surface}");
        assert!(surface.contains("return n >= 3"), "{surface}");
        assert!(
            surface.contains("no Python test that references"),
            "{surface}"
        );
        assert!(!surface.contains("No repair card"), "{surface}");
    }
    let notices = guidance_notices(&seen.annotations);
    assert_eq!(notices.len(), 1, "{}", seen.annotations);
    assert!(notices[0].contains("file=pkg/a.py,line=2,"), "{notices:?}");
    assert!(notices[0].contains(row), "{notices:?}");
    Ok(())
}

#[test]
fn an_unreached_typescript_change_names_the_class_and_changed_line() -> Result<(), String> {
    let seen = surfaces(
        &[
            (
                "package.json",
                "{\"name\":\"p\",\"version\":\"0.0.0\",\"devDependencies\":{\"vitest\":\"1.0.0\"}}\n",
            ),
            (
                "src/calc.ts",
                "export function isBig(n: number): boolean {\n  return n > 10;\n}\n",
            ),
        ],
        &[(
            "src/calc.ts",
            "export function isBig(n: number): boolean {\n  return n >= 10 || n < -10;\n}\n",
        )],
    )?;
    let comment = seen.comment.ok_or("no summary comment")?;
    assert!(comment.contains(&format!("{LABEL}: 1.")), "{comment}");
    assert!(comment.contains("no_static_path in isBig: "), "{comment}");
    assert!(comment.contains("return n >= 10 || n < -10"), "{comment}");
    assert!(!comment.contains("No repair card"), "{comment}");
    Ok(())
}

//! Preview-language changed-line rows in the job summary, the PR summary
//! comment and the annotation (#20330, #20331).
//!
//! An `exposed` change is not counted for manual review, and a counted row
//! names its class, changed line, possible miss and any safe next step.
//! Tests run the real binary through `reports ci-packet`.

#![cfg(all(feature = "lang-python", feature = "lang-typescript"))]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const LABEL: &str = "Changed-line findings requiring manual review";
const TS_PACKAGE: &str =
    "{\"name\":\"p\",\"version\":\"0.0.0\",\"devDependencies\":{\"vitest\":\"1.0.0\"}}\n";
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
    let report = std::fs::read_to_string(root.join("target/ripr/review/comments.json"))
        .map_err(|error| error.to_string())?;
    let report: serde_json::Value =
        serde_json::from_str(&report).map_err(|error| error.to_string())?;
    assert_eq!(report["analysis_scope"]["scope"], "gap_ledger_artifact");
    assert_eq!(report["run_receipt"]["head_sha"], head);
    assert_eq!(report["comments"], serde_json::json!([]));
    assert_eq!(report["summary_only"], serde_json::json!([]));
    assert!(report["suppressed"].as_array().is_some_and(|rows| {
        !rows.is_empty()
            && rows
                .iter()
                .all(|row| row["finding"]["classification"].is_string())
    }));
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

/// RIPR-SPEC-0046, #20331. Check the actual notice and both manual-review
/// rows. A generic instruction elsewhere in the report is not the next step
/// for this finding.
fn assert_manual_guidance(seen: &Surfaces, file: &str, expected: &[&str]) -> Result<(), String> {
    let notices = guidance_notices(&seen.annotations);
    assert_eq!(notices.len(), 1, "{}", seen.annotations);
    assert!(
        notices[0].starts_with(&format!("::notice file={file},line=2,")),
        "{notices:?}"
    );
    let headline = seen
        .summary
        .split_once(&format!("**{LABEL}: 1.**\n"))
        .and_then(|(_, rows)| rows.lines().next())
        .ok_or_else(|| format!("missing summary row: {}", seen.summary))?;
    assert!(
        headline.starts_with(&format!("- `{file}:2`: ")),
        "{headline}"
    );
    let body = seen.comment.as_deref().ok_or("no summary comment")?;
    let comment = body
        .lines()
        .find(|line| line.starts_with(&format!("{LABEL}: 1. First: `{file}:2`")))
        .ok_or_else(|| format!("missing comment row: {body}"))?;
    assert!(!body.contains("No repair card"), "{body}");
    assert!(!seen.summary.contains("No repair card"), "{}", seen.summary);
    assert!(!body.contains("Start the top repair"), "{body}");
    for row in [notices[0], headline, comment] {
        for text in expected {
            assert!(row.contains(text), "missing {text:?} in {row}");
        }
        assert!(!row.contains("No repair card"), "{row}");
        assert!(!row.contains("missing check:"), "{row}");
        assert!(!row.contains("Add a call whose input"), "{row}");
        assert!(!row.contains("ripr agent repair"), "{row}");
    }
    Ok(())
}

#[test]
fn a_python_project_without_tests_gets_the_first_test_step() -> Result<(), String> {
    // A repeated long name must not push the action past the row limit.
    let long = format!("is_big_{}", "part_".repeat(60));
    for (owner, label) in [
        ("is_big", "no_static_path in is_big: "),
        (long.as_str(), "no_static_path in is_big_part_part_"),
    ] {
        let seen = surfaces(
            &[
                (
                    "pyproject.toml",
                    "[project]\nname = \"pkg\"\nversion = \"0\"\n",
                ),
                ("pkg/__init__.py", ""),
                ("pkg/m.py", &PYTHON_BEFORE.replace("is_big", owner)),
            ],
            &[("pkg/m.py", &PYTHON_AFTER.replace("is_big", owner))],
        )?;
        assert_manual_guidance(
            &seen,
            "pkg/m.py",
            &[
                label,
                "return n >= 10",
                "ripr found no Python tests",
                "add a test that calls the changed owner",
            ],
        )?;
    }
    Ok(())
}

#[test]
fn a_python_boundary_without_an_input_keeps_the_inspection_step() -> Result<(), String> {
    let test = r#"from types import SimpleNamespace
from pkg.a import foo

def get_item():
    return SimpleNamespace(size=3)

def test_foo():
    assert foo(5, get_item()) == True
"#;
    let long = format!("size_{}", "measurement_".repeat(22));
    for attribute in ["size", long.as_str()] {
        let source = format!("def foo(a, b):\n    return a > b.{attribute}\n");
        let test = test.replace("size", attribute);
        let seen = surfaces(
            &[
                (
                    "pyproject.toml",
                    "[project]\nname = \"pkg\"\nversion = \"0\"\n",
                ),
                ("pkg/__init__.py", ""),
                ("pkg/a.py", &source),
                ("tests/test_a.py", &test),
            ],
            &[("pkg/a.py", &source.replace("> ", ">= "))],
        )?;
        assert_manual_guidance(
            &seen,
            "pkg/a.py",
            &[
                "weakly_exposed in foo: ",
                "return a >= b.size",
                "static evidence cannot bind",
                "the boundary equality cannot become a repair target",
                "Inspect the related test inputs",
                "check whether it distinguishes this boundary change",
            ],
        )?;
    }
    Ok(())
}

/// Reduced from the withTrailingSlash edit in #20331. The existing exact
/// assertion may already catch the change. Do not ask for a second one.
#[test]
fn a_strong_typescript_check_is_inspected_before_adding_an_input() -> Result<(), String> {
    let before = r#"export function withTrailingSlash(input = ""): string {
  return input.endsWith("/") ? input : input + "/";
}
"#;
    let after = r#"export function withTrailingSlash(input = ""): string {
  return input.endsWith("/") || input === "" ? input : input + "/";
}
"#;
    // The setup file may replace a matcher, so ripr cannot say that the change
    // breaks the test.
    let test = r#"import { expect, test } from "vitest";
import "./setup";
import { withTrailingSlash } from "../src/utils";

test("falsy value", () => {
  expect(withTrailingSlash()).toBe("/");
});
"#;
    let long = format!("withTrailingSlash_{}", "input_".repeat(48));
    for (owner, label) in [
        ("withTrailingSlash", "weakly_exposed in withTrailingSlash: "),
        (long.as_str(), "weakly_exposed in withTrailingSlash_input_"),
    ] {
        let seen = surfaces(
            &[
                ("package.json", TS_PACKAGE),
                ("src/utils.ts", &before.replace("withTrailingSlash", owner)),
                (
                    "test/trailing.test.ts",
                    &test.replace("withTrailingSlash", owner),
                ),
                ("test/setup.ts", "export {};\n"),
            ],
            &[("src/utils.ts", &after.replace("withTrailingSlash", owner))],
        )?;
        assert_manual_guidance(
            &seen,
            "src/utils.ts",
            &[
                label,
                r#"return input.endsWith("/") || input === "" ? input : input + "/";"#,
                "is missing or falsy",
                "check by hand whether that test already notices this change",
                "only if it does not, exercise the changed branch with an input that flips it",
            ],
        )?;
    }
    Ok(())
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
    assert_manual_guidance(
        &seen,
        "pkg/a.py",
        &[
            "no_static_path in scale: ",
            "return n >= 3",
            "no Python test that references",
            "Check the existing tests before adding",
        ],
    )
}

#[test]
fn an_unreached_typescript_change_names_the_class_and_changed_line() -> Result<(), String> {
    let seen = surfaces(
        &[
            ("package.json", TS_PACKAGE),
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
    assert_manual_guidance(
        &seen,
        "src/calc.ts",
        &[
            "no_static_path in isBig: ",
            "return n >= 10 || n < -10",
            "ripr found no TypeScript or JavaScript tests",
            "add a test that calls the changed owner",
        ],
    )
}

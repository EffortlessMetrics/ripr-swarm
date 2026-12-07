//! Render the compact and detailed pages from the same producer reports.
use super::replay::{git, ripr_with_env};
use serde_json::{Value, json};
use std::{error::Error, fs, path::Path};
use tempfile::TempDir;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const TEST: &str = "tests/test_calculator.py";
const LEDGER: &str = "target/ripr/reports/gap-decision-ledger.json";
const START: &str = "target/ripr/reports/start-here.json";
const ACTION: &str = "target/ripr/reports/first-useful-action.json";
const PANEL: &str = "target/ripr/reports/pr-review-front-panel.json";
const PANEL_MD: &str = "ripr/reports/pr-review-front-panel.md";

fn run(root: &Path, args: &[&str]) -> Result<String> {
    let out = ripr_with_env(
        root,
        args,
        &[
            "GITHUB_BASE_REF",
            "GITHUB_EVENT_NAME",
            "GITHUB_EVENT_PATH",
            "RIPR_GATE_MODE",
        ],
        &[],
    )?;
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?)
}

fn fixture() -> Result<TempDir> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::create_dir(root.join("tests"))?;
    fs::write(root.join(".gitignore"), "/target/\n")?;
    fs::write(
        root.join(TEST),
        "import unittest\nfrom calculator import discount\n\nclass DiscountTests(unittest.TestCase):\n    def test_boundary(self):\n        self.assertIsInstance(discount(100), (int, float))\n",
    )?;
    let source = "def discount(total):\n    if total >= 100:\n        return total * 0.9\n    return total\n";
    fs::write(root.join("calculator.py"), source)?;
    git(root, &["init", "-q"])?;
    git(root, &["add", "."])?;
    git(root, &["commit", "-qm", "base"])?;
    fs::write(root.join("calculator.py"), source.replace(">=", ">"))?;
    git(root, &["commit", "-qam", "change threshold"])?;
    fs::create_dir_all(root.join("target/ripr/review"))?;
    fs::write(
        root.join("target/check.json"),
        run(
            root,
            &[
                "check",
                "--root",
                root.to_str().ok_or("non-UTF8 fixture root")?,
                "--base",
                "HEAD~1",
                "--worktree",
                "--json",
            ],
        )?,
    )?;
    run(
        root,
        &[
            "reports",
            "gap-ledger",
            "--root",
            ".",
            "--check-output",
            "target/check.json",
        ],
    )?;
    run(
        root,
        &["first-action", "--root", ".", "--gap-ledger", LEDGER],
    )?;
    run(
        root,
        &[
            "first-pr",
            "--root",
            ".",
            "--base",
            "HEAD~1",
            "--head",
            "HEAD",
            "--gap-ledger",
            LEDGER,
        ],
    )?;
    run(
        root,
        &[
            "pr-review",
            "front-panel",
            "--root",
            ".",
            "--first-action",
            ACTION,
        ],
    )?;
    fs::write(
        root.join("target/ripr/review/comments.json"),
        r#"{"comments":[]}"#,
    )?;
    Ok(temp)
}

fn report(root: &Path, path: &str) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(root.join(path))?)?)
}

#[test]
fn compact_python_test_and_verify_follow_the_available_selection() -> Result<()> {
    let temp = fixture()?;
    let root = temp.path();
    let start = fs::read(root.join(START))?;
    let action = report(root, ACTION)?;
    let verify = action["commands"]["verify"]
        .as_str()
        .ok_or("missing verify")?;
    assert_eq!(action["target"]["file"], TEST);
    for (has_start, has_action) in [(true, true), (false, true), (true, false), (false, false)] {
        if has_start {
            fs::write(root.join(START), &start)?;
        } else {
            fs::remove_file(root.join(START))?;
        }
        if !has_action && root.join(ACTION).exists() {
            fs::remove_file(root.join(ACTION))?;
        }
        let original = fs::read(root.join(TEST))?;
        for fresh in [true, false] {
            if !fresh {
                fs::write(
                    root.join(TEST),
                    "# changed after both reports were written\n",
                )?;
            }
            let page = run(root, &["reports", "ci-summary", "--root", "."])?;
            assert!(page.contains("### Reports in the `ripr-reports` artifact"));
            let wanted = usize::from(fresh && (has_start || has_action));
            let target = format!("- Test target: `{TEST}`");
            assert_eq!(
                page.lines().filter(|line| *line == target).count(),
                wanted,
                "{page}"
            );
            let commands: Vec<_> = page
                .lines()
                .filter(|line| line.starts_with("- Verify after the test edit: "))
                .collect();
            assert_eq!(commands.len(), wanted, "{page}");
            if let [command] = commands.as_slice() {
                assert!(command.contains(verify), "{command}");
            }
        }
        fs::write(root.join(TEST), original)?;
    }
    Ok(())
}

#[test]
fn summary_withholds_copied_front_panel_when_its_source_changes_or_disappears() -> Result<()> {
    let temp = fixture()?;
    let root = temp.path();
    let panel = report(root, PANEL)?;
    assert_eq!(panel["top_issue"]["source"], "first_useful_action");
    let verify = panel["top_issue"]["verify_command"]
        .as_str()
        .ok_or("missing panel verify")?;
    fs::write(
        root.join("target/ripr/reports/index.json"),
        serde_json::to_vec(&json!({"summary": {"start_here": format!("target/{PANEL_MD}")}}))?,
    )?;
    let original_test = fs::read(root.join(TEST))?;
    for state in [
        "fresh",
        "stale",
        "wrong-source",
        "alternate-source",
        "malformed-source",
        "missing",
        "unknown",
        "markdown-only",
        "independent",
    ] {
        match state {
            "wrong-source" => {
                fs::write(root.join(TEST), &original_test)?;
                let mut changed = panel.clone();
                changed["top_issue"]["source_artifact"] = json!("target/missing-action.json");
                fs::write(root.join(PANEL), serde_json::to_vec(&changed)?)?;
            }
            "alternate-source" => {
                fs::copy(root.join(ACTION), root.join("target/other-action.json"))?;
                run(
                    root,
                    &[
                        "pr-review",
                        "front-panel",
                        "--root",
                        ".",
                        "--first-action",
                        "target/other-action.json",
                    ],
                )?;
                fs::remove_file(root.join(ACTION))?;
            }
            "malformed-source" => fs::write(root.join("target/other-action.json"), "{")?,
            "stale" => {
                fs::write(root.join(PANEL), serde_json::to_vec(&panel)?)?;
                fs::write(root.join(TEST), "def test_boundary():\n    assert False\n")?;
            }
            "missing" => {
                fs::write(root.join(PANEL), serde_json::to_vec(&panel)?)?;
            }
            "unknown" => {
                let mut changed = panel.clone();
                changed["top_issue"]["source"] = Value::Null;
                fs::write(root.join(PANEL), serde_json::to_vec(&changed)?)?;
            }
            "markdown-only" => fs::remove_file(root.join(PANEL))?,
            "independent" => {
                let gate = json!({"status":"acknowledged", "decisions":[{"decision":"acknowledged", "repair_route":{"repair_command":"independent-repair"}}]});
                fs::write(root.join("target/gate.json"), serde_json::to_vec(&gate)?)?;
                run(
                    root,
                    &[
                        "pr-review",
                        "front-panel",
                        "--root",
                        ".",
                        "--gate-decision",
                        "target/gate.json",
                    ],
                )?;
                assert_eq!(report(root, PANEL)?["top_issue"]["source"], "gate_decision");
            }
            _ => {}
        }
        let visible = matches!(state, "fresh" | "alternate-source" | "independent");
        for full in [true, false] {
            let mut args = vec!["reports", "ci-summary", "--root", "."];
            if full {
                args.push("--full");
            }
            let page = run(root, &args)?;
            if full {
                let panel_text = page
                    .split_once("### PR review summary")
                    .ok_or("missing panel")?
                    .1
                    .split("### Recommended next test")
                    .next()
                    .ok_or("missing next section")?;
                assert_eq!(
                    panel_text.contains(verify),
                    matches!(state, "fresh" | "alternate-source"),
                    "{state}: {panel_text}"
                );
                assert_eq!(
                    panel_text.contains("independent-repair"),
                    state == "independent",
                    "{state}: {panel_text}"
                );
            }
            assert_eq!(
                page.contains(PANEL_MD),
                visible,
                "{state} full={full}: {page}"
            );
        }
    }
    Ok(())
}

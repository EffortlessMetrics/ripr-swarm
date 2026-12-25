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
    run_with_env(root, args, &[])
}

fn run_with_env(root: &Path, args: &[&str], env: &[(&str, &str)]) -> Result<String> {
    let out = ripr_with_env(
        root,
        args,
        &[
            "GITHUB_BASE_REF",
            "GITHUB_EVENT_NAME",
            "GITHUB_EVENT_PATH",
            "RIPR_GATE_MODE",
        ],
        env,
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

/// Check both the dedicated panel section and every navigation route on the page.
fn assert_panel(root: &Path, markdown: bool, expected_text: Option<&str>) -> Result<()> {
    for full in [true, false] {
        let mut args = vec!["reports", "ci-summary", "--root", "."];
        if full {
            args.push("--full");
        }
        let page = run(root, &args)?;
        if full {
            let (_, rest) = page
                .split_once("### PR review summary")
                .ok_or("missing panel section")?;
            let (panel, _) = rest
                .split_once("### Recommended next test")
                .ok_or("missing next section")?;
            if let Some(text) = expected_text {
                assert!(panel.contains(text), "{panel}");
            } else {
                assert!(!panel.contains("PR review at a glance"), "{panel}");
            }
        }
        let linked = page
            .lines()
            .any(|line| line.contains(PANEL_MD) && !line.contains("--out-md"));
        assert_eq!(linked, markdown, "{page}");
    }
    Ok(())
}

fn index_panel(root: &Path) -> Result<()> {
    fs::write(
        root.join("target/ripr/reports/index.json"),
        serde_json::to_vec(&json!({"summary": {"start_here": format!("target/{PANEL_MD}")}}))?,
    )?;
    Ok(())
}

#[test]
fn front_panel_follows_the_named_action_through_edits_and_removal() -> Result<()> {
    let temp = fixture()?;
    let root = temp.path();
    index_panel(root)?;
    let panel = report(root, PANEL)?;
    assert_eq!(panel["top_issue"]["source"], "first_useful_action");
    let verify = panel["top_issue"]["verify_command"]
        .as_str()
        .ok_or("missing panel verify")?;
    assert_panel(root, true, Some(verify))?;
    let original = fs::read(root.join(TEST))?;
    fs::write(root.join(TEST), "# changed since the panel was written\n")?;
    assert_panel(root, false, None)?;

    fs::write(root.join(TEST), original)?;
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
    assert_panel(root, true, Some(verify))?;
    fs::write(root.join("target/other-action.json"), "{")?;
    assert_panel(root, false, None)?;
    fs::remove_file(root.join("target/other-action.json"))?;
    assert_panel(root, false, None)
}

#[test]
fn unknown_action_or_panel_provenance_withholds_the_copy() -> Result<()> {
    let temp = fixture()?;
    let root = temp.path();
    index_panel(root)?;
    let panel = report(root, PANEL)?;
    let original = fs::read(root.join(ACTION))?;
    let mut action = report(root, ACTION)?;
    action["selected"]
        .as_object_mut()
        .ok_or("missing selection")?
        .remove("source");
    fs::write(root.join(ACTION), serde_json::to_vec(&action)?)?;
    assert_panel(root, false, None)?;
    fs::write(root.join(ACTION), original)?;
    for (key, value) in [
        ("source", Value::Null),
        ("source_artifact", json!("target/other-action.json")),
    ] {
        let mut changed = panel.clone();
        changed["top_issue"][key] = value;
        fs::write(root.join(PANEL), serde_json::to_vec(&changed)?)?;
        assert_panel(root, false, None)?;
    }
    fs::remove_file(root.join(PANEL))?;
    assert_panel(root, false, None)?;
    fs::remove_file(root.join(PANEL).with_extension("md"))?;
    assert_panel(root, false, None)
}

#[test]
fn independent_gate_panel_links_only_its_own_markdown() -> Result<()> {
    let temp = fixture()?;
    let root = temp.path();
    index_panel(root)?;
    fs::write(root.join(TEST), "# changed since the panel was written\n")?;
    let gate = json!({"status":"acknowledged", "decisions":[{"decision":"acknowledged", "repair_route":{"repair_command":"independent-repair"}}]});
    fs::write(root.join("target/gate.json"), serde_json::to_vec(&gate)?)?;
    for default_md in [false, true] {
        let mut args = vec![
            "pr-review",
            "front-panel",
            "--root",
            ".",
            "--gate-decision",
            "target/gate.json",
        ];
        if !default_md {
            args.extend(["--out-md", "target/new-panel.md"]);
        }
        run(root, &args)?;
        assert_eq!(report(root, PANEL)?["top_issue"]["source"], "gate_decision");
        assert_panel(root, default_md, Some("independent-repair"))?;
    }
    // The opposite writer can leave the default gate JSON beside Python Markdown.
    run(
        root,
        &[
            "pr-review",
            "front-panel",
            "--root",
            ".",
            "--first-action",
            ACTION,
            "--out",
            "target/other-panel.json",
        ],
    )?;
    assert_eq!(report(root, PANEL)?["top_issue"]["source"], "gate_decision");
    assert_panel(root, false, Some("independent-repair"))?;
    Ok(())
}

#[test]
fn blocked_gate_keeps_its_panel_with_an_empty_first_action() -> Result<()> {
    let temp = fixture()?;
    let root = temp.path();
    fs::write(root.join("target/no-guidance.json"), r#"{"comments":[]}"#)?;
    run(
        root,
        &[
            "first-action",
            "--root",
            ".",
            "--pr-guidance",
            "target/no-guidance.json",
        ],
    )?;
    assert!(report(root, ACTION)?["selected"].is_null());
    fs::write(root.join("target/gate.json"), r#"{"status":"blocked"}"#)?;
    run(
        root,
        &[
            "pr-review",
            "front-panel",
            "--root",
            ".",
            "--first-action",
            ACTION,
            "--gate-decision",
            "target/gate.json",
        ],
    )?;
    assert_eq!(
        report(root, PANEL)?["top_issue"]["source"],
        "first_useful_action"
    );
    let page = run(root, &["reports", "ci-summary", "--root", ".", "--full"])?;
    assert!(
        page.contains("Configured gate blocked one new policy-eligible gap."),
        "{page}"
    );
    assert!(page.contains(PANEL_MD));
    Ok(())
}

#[test]
fn panel_paths_relative_to_the_producer_directory_follow_its_root() -> Result<()> {
    let temp = fixture()?;
    let root = temp.path();
    let parent = root.parent().ok_or("fixture parent")?;
    let repo = root
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("fixture name")?;
    let dotted = format!("./{repo}");
    for (declared, prefix) in [(repo, repo), (&dotted, repo), (repo, &dotted)] {
        run(
            parent,
            &[
                "pr-review",
                "front-panel",
                "--root",
                declared,
                "--first-action",
                &format!("{prefix}/{ACTION}"),
                "--out",
                &format!("{prefix}/{PANEL}"),
                "--out-md",
                &format!("{prefix}/target/{PANEL_MD}"),
            ],
        )?;
        let page = run(parent, &["reports", "ci-summary", "--root", repo, "--full"])?;
        assert!(page.contains("#### PR review at a glance"), "{page}");
        assert!(page.contains(PANEL_MD), "{page}");
    }
    fs::write(root.join(TEST), "# changed test\n")?;
    assert_panel(root, false, None)
}

#[test]
fn stale_action_withholds_the_copy_and_reports_the_current_blocked_gate() -> Result<()> {
    let temp = fixture()?;
    let root = temp.path();
    let gate = root.join("target/gate.json");
    fs::write(&gate, r#"{"mode":"baseline-check","status":"blocked"}"#)?;
    run(
        root,
        &[
            "pr-review",
            "front-panel",
            "--root",
            ".",
            "--first-action",
            ACTION,
            "--gate-decision",
            "target/gate.json",
        ],
    )?;
    let panel = report(root, PANEL)?;
    assert_eq!(panel["top_issue"]["source"], "first_useful_action");
    let verify = panel["top_issue"]["verify_command"]
        .as_str()
        .ok_or("panel verify")?;
    fs::write(root.join(TEST), "# changed test\n")?;
    for (saved_mode, status, configured_mode, expected) in [
        (
            Some("baseline-check"),
            "blocked",
            Some("baseline-check"),
            true,
        ),
        (
            Some("baseline-check"),
            "blocked",
            Some("visible-only"),
            false,
        ),
        (Some("baseline-check"), "blocked", None, false),
        (Some("baseline-check"), "blocked", Some(""), false),
        (None, "blocked", Some("baseline-check"), false),
        (Some("unknown"), "blocked", Some("unknown"), false),
        (Some(""), "blocked", Some(""), false),
        (
            Some("baseline-check"),
            "pass",
            Some("baseline-check"),
            false,
        ),
    ] {
        let mut decision = json!({"status": status});
        if let Some(mode) = saved_mode {
            decision["mode"] = json!(mode);
        }
        fs::write(&gate, serde_json::to_vec(&decision)?)?;
        let env = configured_mode.map(|mode| ("RIPR_GATE_MODE", mode));
        for full in [false, true] {
            let mut args = vec!["reports", "ci-summary", "--root", "."];
            if full {
                args.push("--full");
            }
            let page = run_with_env(root, &args, env.as_slice())?;
            assert_eq!(
                page.contains("The current gate decision is blocked."),
                expected,
                "saved={saved_mode:?} run={configured_mode:?} status={status} full={full}: {page}"
            );
            assert!(!page.contains(verify) && !page.contains(PANEL_MD), "{page}");
        }
    }
    Ok(())
}

/// #17926: on a pull request that changed only Python, the generated
/// workflow's PR-guidance step renders `comments.json` from the pull
/// request's own `check.json` through the gap-ledger route, so the summary
/// comment and the annotations carry the Python card.
#[test]
fn python_only_pull_request_guidance_carries_the_python_card() -> Result<()> {
    let temp = fixture()?;
    let root = temp.path();
    git(root, &["update-ref", "refs/remotes/origin/main", "HEAD~1"])?;
    let pr = [
        ("GITHUB_EVENT_NAME", "pull_request"),
        ("GITHUB_BASE_REF", "main"),
    ];
    let step = |name: &str| -> Result<String> {
        run_with_env(
            root,
            &["reports", "ci-packet", "--root", ".", "--step", name],
            &pr,
        )
    };
    let log = step("Run RIPR PR guidance report")?;
    assert!(
        log.contains("rendering the review comments from the pull request's gap ledger"),
        "{log}"
    );
    let comments = report(root, "target/ripr/review/comments.json")?;
    assert_eq!(comments["analysis_scope"]["scope"], "gap_ledger_artifact");
    assert_eq!(
        comments["inputs"]["gap_ledger"],
        "target/ripr/pr/gap-decision-ledger.json"
    );
    assert_eq!(comments["analysis_outcome"]["analysis_complete"], true);
    let card = &comments["comments"][0];
    assert_eq!(card["language"], "python", "{comments}");
    assert_eq!(card["placement"]["path"], "calculator.py");
    assert_eq!(card["placement"]["line"], 2);
    // The repository gap ledger is not overwritten by the PR's.
    assert!(
        root.join("target/ripr/pr/gap-decision-ledger.json")
            .is_file()
    );

    let annotations = step("Emit RIPR PR guidance annotations")?;
    assert!(
        annotations.contains("file=calculator.py,line=2,title=RIPR targeted test guidance::"),
        "{annotations}"
    );
    // The head the producer resolved, which the summary checks it against.
    let head = comments["run_receipt"]["head_sha"]
        .as_str()
        .ok_or("comments.json names no resolved head")?
        .to_owned();
    run(
        root,
        &[
            "pr-comments",
            "summary",
            "--root",
            ".",
            "--pull-request",
            "7",
            "--head-sha",
            head.trim(),
            "--run-url",
            "https://github.com/o/r/actions/runs/1",
        ],
    )?;
    let body = report(root, "target/ripr/review/summary/summary-request.json")?["body"]
        .as_str()
        .ok_or("summary request has no body")?
        .to_owned();
    assert!(body.contains("1 changed-behavior spot where"), "{body}");
    assert!(body.contains("| `calculator.py:2` |"), "{body}");
    assert!(!body.contains("did not complete"), "{body}");
    Ok(())
}

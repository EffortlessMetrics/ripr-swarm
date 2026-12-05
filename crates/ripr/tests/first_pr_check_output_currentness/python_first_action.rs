use super::{check, fixture, fs, git, ripr, text};
use serde_json::{Value, json};
use std::path::Path;

const LEDGER: &str = "target/ripr/reports/gap-decision-ledger.json";
const FIRST: &str = "target/ripr/reports/first-useful-action.json";

fn read(root: &Path, file: &str) -> Result<Value, Box<dyn std::error::Error>> {
    Ok(serde_json::from_slice(&fs::read(root.join(file))?)?)
}

fn generate(root: &Path) -> Result<Value, Box<dyn std::error::Error>> {
    fs::create_dir_all(root.join("target/ripr/reports"))?;
    fs::write(
        root.join("target/check.json"),
        serde_json::to_vec(&check(root)?)?,
    )?;
    ripr(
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
    read(root, LEDGER)
}

fn first(root: &Path) -> Result<Value, Box<dyn std::error::Error>> {
    ripr(
        root,
        &["first-action", "--root", ".", "--gap-ledger", LEDGER],
    )?;
    read(root, FIRST)
}

fn ci(
    root: &Path,
    args: &[&str],
    event: Option<&Path>,
) -> Result<String, Box<dyn std::error::Error>> {
    let mut cmd = super::fixture_command(root, env!("CARGO_BIN_EXE_ripr"));
    cmd.args(["reports"])
        .args(args)
        .env_remove("GITHUB_EVENT_PATH")
        .env_remove("GITHUB_EVENT_NAME")
        .env_remove("GITHUB_BASE_REF")
        .env_remove("RIPR_GATE_MODE");
    if let Some(event) = event {
        cmd.env("GITHUB_EVENT_PATH", event);
    }
    let out = cmd.output()?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?)
}

#[test]
fn python_ledger_reaches_first_action_and_ci_panel() -> Result<(), Box<dyn std::error::Error>> {
    let root = fixture()?;
    git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD~1"])?;
    let ledger = generate(&root)?;
    let row = &ledger["records"][0];
    assert_eq!(row["language"], "python");
    assert_eq!(row["gap_state"], "actionable");
    assert_eq!(
        row["projection_eligibility"]["gate_candidate"]["eligible"],
        false
    );
    let action = first(&root)?;
    assert_eq!(action["status"], "actionable", "{action}");
    assert_eq!(action["inputs"]["gap_ledger"], LEDGER);
    assert!(action["inputs"]["ledger"].is_null());
    assert_eq!(
        action["selected"]["canonical_gap_id"],
        row["canonical_gap_id"]
    );
    assert_eq!(action["target"]["file"], "tests/test_calculator.py");
    assert_eq!(
        action["commands"]["verify"],
        row["verification_commands"][0]
    );
    assert!(action["commands"]["command_specs"]["verify"].is_null());
    assert!(
        action["why"]
            .as_str()
            .is_some_and(|why| why.contains("Python preview"))
    );
    git(&root, &["update-ref", "refs/remotes/origin/other", "HEAD"])?;
    let other = root.join("different-base.json");
    fs::write(&other, br#"{"repository":{"default_branch":"other"}}"#)?;
    ci(
        &root,
        &[
            "ci-packet",
            "--step",
            "Render RIPR first useful action",
            "--root",
            ".",
            "--quiet",
        ],
        Some(&other),
    )?;
    assert_eq!(read(&root, FIRST)?["status"], "stale");
    let event = root.join("event.json");
    fs::write(&event, br#"{"repository":{"default_branch":"main"}}"#)?;
    for valid_base in [false, true] {
        // Full packet, including replacement of the primary ledger from repo exposure.
        let event = valid_base.then_some(event.as_path());
        ci(&root, &["ci-packet", "--root", ".", "--quiet"], event)?;
        assert_eq!(
            read(&root, LEDGER)?["inputs"]["source_kind"],
            "repo_exposure"
        );
        assert_eq!(
            read(&root, FIRST)?["selected"]["canonical_gap_id"],
            row["canonical_gap_id"]
        );
        ci(
            &root,
            &[
                "ci-packet",
                "--step",
                "Render RIPR first useful action",
                "--root",
                ".",
                "--quiet",
            ],
            event,
        )?;
        assert_eq!(
            read(&root, FIRST)?["selected"]["canonical_gap_id"],
            row["canonical_gap_id"]
        );
        let summary = ci(&root, &["ci-summary", "--root", "."], event)?;
        let panel = summary
            .split_once("#### First-run status")
            .ok_or("missing first-run panel")?
            .1;
        let panel = panel
            .split("\n\n")
            .find(|line| line.contains("- Status:"))
            .ok_or("missing panel status")?;
        assert!(panel.contains("- Status: `actionable`"), "{panel}");
        assert!(panel.contains("tests/test_calculator.py"), "{panel}");
        assert!(
            panel.contains(
                row["canonical_gap_id"]
                    .as_str()
                    .ok_or("missing gap identity")?
            ),
            "{panel}"
        );
        assert_eq!(
            root.join("target/ripr/reports/start-here.json").is_file(),
            valid_base
        );
    }
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn python_ledger_rejects_unusable_inputs() -> Result<(), Box<dyn std::error::Error>> {
    let root = fixture()?;
    let ledger = generate(&root)?;
    let path = root.join(LEDGER);
    for (pointer, value) in [
        ("/records", json!([])),
        ("/records/0/gap_state", json!("static_limitation")),
        ("/records/0/scope", json!("baseline")),
        ("/records/0/language", json!("perl")),
        ("/records/0/source_currentness", json!("historical")),
        (
            "/records/0/projection_eligibility/agent_packet/eligible",
            json!(false),
        ),
        ("/records/0/repair_route", Value::Null),
        ("/records/0/verification_commands", json!([])),
        ("/records/0/gap_id", json!("gap:pr:other")),
        ("/input_root", json!(text(&root.join("other"))?)),
        ("/root", json!(text(&root.join("other"))?)),
        (
            "/check_output_provenance/head/commit",
            json!("unrelated-head"),
        ),
        (
            "/check_output_provenance/base_commit",
            json!("unrelated-base"),
        ),
        ("/check_output_provenance/source_subject", Value::Null),
        ("/source_subject", Value::Null),
        ("/status", json!("blocked")),
    ] {
        let mut input = ledger.clone();
        *input
            .pointer_mut(pointer)
            .ok_or_else(|| format!("absent control {pointer}"))? = value;
        fs::write(&path, serde_json::to_vec(&input)?)?;
        let action = first(&root)?;
        assert_ne!(action["status"], "actionable", "{pointer}: {action}");
        if pointer == "/records" || pointer == "/records/0/gap_state" {
            assert_eq!(action["status"], "no_actionable_seam");
        }
    }
    let mut unbound = ledger.clone();
    for pointer in [
        "/input_root",
        "/check_output_provenance/root",
        "/check_output_provenance/source_root_raw",
    ] {
        *unbound.pointer_mut(pointer).ok_or("producer root")? = json!(".");
    }
    fs::write(&path, serde_json::to_vec(&unbound)?)?;
    assert_eq!(first(&root)?["status"], "stale");

    let mut stale = ledger.clone();
    stale["stale"] = json!(true);
    fs::write(&path, serde_json::to_vec(&stale)?)?;
    assert_ne!(first(&root)?["status"], "actionable");
    let mut ambiguous = ledger.clone();
    ambiguous["records"] = json!([ledger["records"][0], ledger["records"][0]]);
    fs::write(&path, serde_json::to_vec(&ambiguous)?)?;
    assert_ne!(first(&root)?["status"], "actionable");
    let mut mislabeled = ledger.clone();
    mislabeled["records"][0]["language"] = json!("rust");
    mislabeled["records"][0]["language_status"] = json!("stable");
    fs::write(&path, serde_json::to_vec(&mislabeled)?)?;
    assert_ne!(first(&root)?["status"], "actionable");

    for pointer in [
        "/kind",
        "/inputs/source_kind",
        "/check_output_provenance/head/commit",
    ] {
        let mut mismatch = ledger.clone();
        *mismatch.pointer_mut(pointer).ok_or(pointer)? = json!("mismatch");
        fs::write(&path, serde_json::to_vec(&mismatch)?)?;
        assert_ne!(first(&root)?["status"], "actionable", "{pointer}");
        ripr(
            &root,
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
        let start = read(&root, "target/ripr/reports/start-here.json")?;
        assert_eq!(start["status"], "blocked", "{pointer}: {start}");
    }
    let panel = ci(&root, &["ci-summary", "--root", "."], None)?;
    let status = panel
        .split_once("#### First-run status")
        .ok_or("missing panel")?
        .1
        .lines()
        .find(|line| line.starts_with("- Status: "))
        .ok_or("missing status")?;
    assert_eq!(status, "- Status: `blocked`");
    fs::write(&path, b"{broken")?;
    let malformed = first(&root)?;
    assert_ne!(malformed["status"], "actionable");
    assert!(
        !malformed["warnings"]
            .as_array()
            .ok_or("warnings")?
            .is_empty()
    );
    fs::write(&path, serde_json::to_vec(&ledger)?)?;
    fs::write(root.join("tests/test_calculator.py"), super::STRONG)?;
    assert_ne!(
        first(&root)?["status"],
        "actionable",
        "test changed after ledger production"
    );
    // A fresh empty diff is a genuine no-gap control, with a producer-owned
    // zero count and no stale row left over from the previous run.
    let clean = ripr(
        &root,
        &[
            "check",
            "--root",
            text(&root)?,
            "--base",
            "HEAD",
            "--committed",
            "--json",
        ],
    )?;
    fs::write(root.join("target/check.json"), clean)?;
    ripr(
        &root,
        &[
            "reports",
            "gap-ledger",
            "--root",
            ".",
            "--check-output",
            "target/check.json",
        ],
    )?;
    assert_eq!(read(&root, LEDGER)?["summary"]["records_total"], 0);
    assert_eq!(first(&root)?["status"], "no_actionable_seam");
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn nested_python_verify_keeps_its_project_directory() -> Result<(), Box<dyn std::error::Error>> {
    let root = fixture()?;
    let project = root.join("py package");
    fs::create_dir(&project)?;
    git(&root, &["mv", "calculator.py", "tests", "py package/"])?;
    fs::write(root.join("ripr.toml"), "[languages]\nenabled=['python']\n")?;
    fs::create_dir(project.join("pkg"))?;
    fs::write(project.join("pkg/__init__.py"), "")?;
    fs::rename(
        project.join("calculator.py"),
        project.join("pkg/calculator.py"),
    )?;
    fs::write(
        project.join("tests/test_calculator.py"),
        "from pkg.calculator import discount\n\ndef test_boundary():\n    assert discount(105) > 0\n",
    )?;
    fs::write(
        project.join("pyproject.toml"),
        "[project]\nname='pricing'\nversion='0.1'\n",
    )?;
    git(&root, &["add", "."])?;
    git(&root, &["commit", "-qm", "nested Python project"])?;
    let source = project.join("pkg/calculator.py");
    fs::write(
        &source,
        fs::read_to_string(&source)?.replace("total > 100", "total >= 100"),
    )?;
    git(&root, &["add", "-u"])?;
    git(&root, &["commit", "-qm", "move equality boundary"])?;
    let ledger = generate(&root)?;
    let row = &ledger["records"][0];
    assert_eq!(row["verify_cwd"], "py package", "{ledger}");
    let action = first(&root)?;
    assert_eq!(action["status"], "actionable", "{action}");
    let verify = action["commands"]["verify"]
        .as_str()
        .ok_or("nested verify")?;
    assert!(verify.starts_with("(cd -P -- "), "{verify}");
    assert!(verify.contains("py package"), "{verify}");
    assert!(
        action["why"]
            .as_str()
            .is_some_and(|why| why.contains("Git Bash on Windows"))
    );
    assert_ne!(Some(verify), row["verification_commands"][0].as_str());
    let mut invalid = ledger.clone();
    invalid["records"][0]["verify_cwd"] = json!("..");
    fs::write(root.join(LEDGER), serde_json::to_vec(&invalid)?)?;
    assert_ne!(first(&root)?["status"], "actionable");
    fs::remove_dir_all(root)?;
    Ok(())
}

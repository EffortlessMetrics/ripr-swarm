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
    ripr(&root, &["reports", "index", "--root", "."])?;
    let index = fs::read_to_string(root.join("target/ripr/reports/index.md"))?;
    if !index.contains("First useful action: stale (") {
        return Err("the index lost the producer's stale first-action status".into());
    }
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
fn isolated_first_action_without_prior_report() -> Result<(), Box<dyn std::error::Error>> {
    isolated_first_action_retry(false)
}

#[test]
fn isolated_first_action_after_canonical_report() -> Result<(), Box<dyn std::error::Error>> {
    isolated_first_action_retry(true)
}

fn isolated_first_action_retry(prior_report: bool) -> Result<(), Box<dyn std::error::Error>> {
    const SAVED: &str = "target/ripr/reports/first-run-gap-decision-ledger.json";
    let root = fixture()?;
    let ledger = generate(&root)?;
    let row = &ledger["records"][0];
    assert_eq!(row["language"], "python");
    if prior_report {
        assert_eq!(first(&root)?["inputs"]["gap_ledger"], LEDGER);
    }
    fs::write(
        root.join("target/ripr/reports/repo-exposure.json"),
        ripr(
            &root,
            &["check", "--root", ".", "--format", "repo-exposure-json"],
        )?,
    )?;
    git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD~1"])?;
    let event = root.join("event.json");
    fs::write(&event, br#"{"repository":{"default_branch":"main"}}"#)?;
    let step = |name| {
        ci(
            &root,
            &["ci-packet", "--step", name, "--root", ".", "--quiet"],
            Some(&event),
        )
    };
    step("Render RIPR gap decision ledger")?;
    assert_eq!(
        read(&root, LEDGER)?["inputs"]["source_kind"],
        "repo_exposure"
    );
    assert_eq!(read(&root, SAVED)?, ledger);
    assert_eq!(root.join(FIRST).exists(), prior_report);

    // Keep the prior-report case intact on its first attempt. Every later
    // attempt must produce a fresh artifact despite the advisory stage exit.
    step("Render RIPR first useful action")?;
    let action = read(&root, FIRST)?;
    let retry = || -> Result<Value, Box<dyn std::error::Error>> {
        fs::remove_file(root.join(FIRST))?;
        step("Render RIPR first useful action")?;
        read(&root, FIRST)
    };
    assert_eq!(action["inputs"]["gap_ledger"], SAVED);
    assert_eq!(action["status"], "actionable");
    assert_eq!(
        action["selected"]["canonical_gap_id"],
        row["canonical_gap_id"]
    );
    assert_eq!(
        action["commands"]["verify"],
        row["verification_commands"][0]
    );

    // Equivalent JSON from another write still differs from the selected pair.
    for name in [LEDGER, SAVED] {
        let path = root.join(name);
        let original = fs::read(&path)?;
        let mut changed = original.clone();
        changed.push(b'\n');
        fs::write(&path, changed)?;
        let unbound = retry()?;
        assert_eq!(unbound["inputs"]["gap_ledger"], LEDGER);
        assert!(unbound["commands"]["verify"].is_null());
        fs::write(&path, original)?;
    }
    assert_eq!(retry()?["inputs"]["gap_ledger"], SAVED);

    // Refuse the saved ledger for either a different range or changed test bytes.
    git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"])?;
    let wrong_range = retry()?;
    git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD~1"])?;
    fs::write(root.join("tests/test_calculator.py"), super::STRONG)?;
    let changed_test = retry()?;
    for refused in [wrong_range, changed_test] {
        assert_eq!(refused["inputs"]["gap_ledger"], LEDGER);
        assert_ne!(refused["status"], "actionable");
        assert!(refused["selected"]["canonical_gap_id"].is_null());
        assert!(refused["commands"]["verify"].is_null());
    }
    // A later ledger step can choose canonical while the older Python bytes
    // still validate. Its isolated retry must honor that newer choice.
    fs::write(root.join("tests/test_calculator.py"), super::WEAK)?;
    assert_eq!(retry()?["inputs"]["gap_ledger"], SAVED);
    let mut incomplete = ledger.clone();
    incomplete["analysis_outcome"]["analysis_complete"] = json!(false);
    fs::write(root.join(LEDGER), serde_json::to_vec(&incomplete)?)?;
    step("Render RIPR gap decision ledger")?;
    assert_eq!(
        read(&root, LEDGER)?["inputs"]["source_kind"],
        "repo_exposure"
    );
    assert_eq!(read(&root, SAVED)?, ledger);
    let after_replacement = retry()?;
    assert_eq!(after_replacement["inputs"]["gap_ledger"], LEDGER);
    assert_ne!(after_replacement["status"], "actionable");
    assert!(after_replacement["commands"]["verify"].is_null());
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn saved_python_start_tracks_ledger_and_test_bytes() -> Result<(), Box<dyn std::error::Error>> {
    let root = fixture()?;
    generate(&root)?;
    const START: &str = "target/ripr/reports/start-here.json";
    let absolute_ledger = root.join(LEDGER);
    let write_action = |path| {
        ripr(
            &root,
            &["first-action", "--root", ".", "--gap-ledger", path],
        )
    };
    write_action(text(&absolute_ledger)?)?;
    let first_pr = [
        "first-pr",
        "--root",
        ".",
        "--base",
        "HEAD~1",
        "--head",
        "HEAD",
        "--gap-ledger",
        LEDGER,
    ];
    let mut check_pr = first_pr.to_vec();
    check_pr.push("--check");
    ripr(&root, &first_pr)?;
    ripr(&root, &check_pr)?;
    let packet = read(&root, START)?;
    let saved_packet = fs::read(root.join(START))?;
    let alternate_ledger = root.join("target/independent-ledger.json");
    fs::copy(&absolute_ledger, &alternate_ledger)?;
    let verify = packet["selected"]["verify_command"]
        .as_str()
        .ok_or("missing verify command")?;
    let gap_id = packet["selected"]["canonical_gap_id"]
        .as_str()
        .ok_or("missing gap ID")?;
    // A real packet index gives both the early navigation and the later artifact list a start.
    ripr(&root, &["reports", "index", "--root", "."])?;
    let index = read(&root, "target/ripr/reports/index.json")?;
    assert_eq!(
        index["summary"]["start_here"],
        "target/ripr/reports/start-here.md"
    );
    // A readable comments envelope enables the generated workflow's compact page.
    fs::create_dir_all(root.join("target/ripr/review"))?;
    fs::write(
        root.join("target/ripr/review/comments.json"),
        br#"{"comments":[]}"#,
    )?;
    let full = || ci(&root, &["ci-summary", "--root", ".", "--full"], None);
    let compact = || ci(&root, &["ci-summary", "--root", "."], None);
    let assert_stale = |panel_status: &str,
                        stale_start: bool,
                        stale_action: bool|
     -> Result<(), Box<dyn std::error::Error>> {
        let full = full()?;
        let compact = compact()?;
        assert!(
            full.contains(&format!(
                "#### First-run status\n- Status: `{panel_status}`"
            )),
            "{full}"
        );
        assert!(
            compact.contains("### Reports in the `ripr-reports` artifact"),
            "{compact}"
        );
        for page in [&full, &compact] {
            assert!(!page.contains(verify), "{page}");
            assert!(!page.contains(gap_id), "{page}");
            for line in page.lines() {
                if (stale_start
                    && (line.contains("start-here.md") || line.contains("start-here.json")))
                    || (stale_action
                        && (line.contains("first-useful-action.md")
                            || line.contains("first-useful-action.json")))
                {
                    assert!(line.contains("stale"), "{line}");
                }
            }
        }
        Ok(())
    };
    let current = full()?;
    assert!(current.contains("- Selected state: `top_gap`"), "{current}");
    assert!(current.contains(verify), "{current}");
    assert!(current.contains(gap_id), "{current}");
    assert!(
        current.contains("- Start here: `target/ripr/reports/start-here.md`"),
        "{current}"
    );

    fs::write(root.join("tests/test_calculator.py"), super::STRONG)?;
    assert_stale("stale", true, true)?;
    let refusal = ripr(&root, &check_pr)
        .err()
        .ok_or("check must refuse edited tests")?;
    assert!(refusal.contains("stale_evidence"), "{refusal}");
    assert_eq!(fs::read(root.join(START))?, saved_packet);

    // Recompose only first-pr. Its current blocked reason and the older
    // actionable first action coexist at their normal output paths.
    ripr(&root, &first_pr)?;
    let blocked = read(&root, START)?;
    let reason = blocked["selected"]["message"]
        .as_str()
        .ok_or("blocked reason")?;
    assert!(!reason.is_empty());
    for page in [full()?, compact()?] {
        assert!(page.contains(reason), "{page}");
    }
    assert_stale("blocked", false, true)?;

    fs::remove_file(root.join(START))?;
    fs::remove_file(root.join("target/ripr/reports/start-here.md"))?;
    ripr(&root, &["reports", "index", "--root", "."])?;
    assert_stale("stale", false, true)?;
    fs::write(root.join(START), &saved_packet)?;
    assert_eq!(first(&root)?["status"], "stale");
    assert_stale("stale", true, false)?;

    fs::write(root.join("tests/test_calculator.py"), super::WEAK)?;
    write_action(text(&absolute_ledger)?)?;
    assert!(full()?.contains("- Selected state: `top_gap`"));
    let empty = ripr(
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
    fs::write(root.join("target/check.json"), empty)?;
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
    assert_stale("stale", true, true)?;
    // Another producer ledger still proves the same gap on the unchanged
    // checkout. A stale start packet must not suppress that independent action.
    write_action(text(&alternate_ledger)?)?;
    assert!(full()?.contains(verify));
    assert!(compact()?.contains("first-useful-action.md"));
    assert_eq!(first(&root)?["status"], "no_actionable_seam");
    assert_stale("stale", true, false)?;
    fs::remove_dir_all(root)?;
    Ok(())
}

fn assert_first_pr_python_range(route: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
    let root = fixture()?;
    let ledger = generate(&root)?;
    let gap_id = ledger["records"][0]["gap_id"]
        .as_str()
        .ok_or("missing gap id")?;
    for base in ["HEAD~1", "HEAD"] {
        let mut args = vec!["first-pr", "--root", ".", "--base", base, "--head", "HEAD"];
        args.extend_from_slice(route);
        let mut check_args = args.clone();
        check_args.push("--check");
        if base == "HEAD" {
            let refusal = ripr(&root, &check_args)
                .err()
                .ok_or("check accepted the saved repair for another range")?;
            assert!(refusal.contains("stale_evidence"), "{args:?}: {refusal}");
        }
        ripr(&root, &args)?;
        let packet = read(&root, "target/ripr/reports/start-here.json")?;
        if base == "HEAD~1" {
            assert_eq!(packet["selected"]["state"], "top_gap", "{args:?}");
            assert_eq!(packet["selected"]["gap_id"], gap_id);
            assert!(packet["commands"]["verify"].is_string());
            ripr(&root, &check_args)?;
        } else {
            assert_eq!(packet["selected"]["state"], "blocked_artifact", "{args:?}");
            assert!(packet["commands"]["verify"].is_null());
            let refusal = ripr(&root, &check_args)
                .err()
                .ok_or("check accepted the blocked packet")?;
            assert!(
                refusal.contains("records the blocked state"),
                "{args:?}: {refusal}"
            );
        }
    }
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn default_ledger_python_range() -> Result<(), Box<dyn std::error::Error>> {
    assert_first_pr_python_range(&[])
}

#[test]
fn explicit_ledger_python_range() -> Result<(), Box<dyn std::error::Error>> {
    assert_first_pr_python_range(&["--gap-ledger", LEDGER])
}

#[test]
fn direct_check_output_python_range() -> Result<(), Box<dyn std::error::Error>> {
    assert_first_pr_python_range(&["--check-output", "target/check.json"])
}

const SAVED_PR: &[&str] = &[
    "first-pr", "--root", ".", "--base", "HEAD~1", "--head", "HEAD",
];
const START_HERE: &str = "target/ripr/reports/start-here.json";

#[test]
fn persisted_direct_python_repair_binds_the_checkout() -> Result<(), Box<dyn std::error::Error>> {
    let root = fixture()?;
    fs::create_dir_all(root.join("target"))?;
    fs::write(
        root.join("target/check.json"),
        serde_json::to_vec(&check(&root)?)?,
    )?;
    let mut direct = SAVED_PR.to_vec();
    direct.extend(["--check-output", "target/check.json"]);
    ripr(&root, &direct)?;
    let selected = read(&root, START_HERE)?["selected"].clone();
    assert_eq!(selected["state"], "top_gap");
    direct.push("--check");
    ripr(&root, &direct)?;

    ripr(&root, SAVED_PR)?;
    let saved = read(&root, START_HERE)?;
    assert_eq!(saved["selected"]["state"], "top_gap");
    assert_eq!(saved["selected"]["gap_id"], selected["gap_id"]);
    assert_eq!(
        saved["selected"]["verify_command"],
        selected["verify_command"]
    );
    let mut validate = SAVED_PR.to_vec();
    validate.push("--check");
    ripr(&root, &validate)?;

    // Identical commits and file bytes still belong to a different checkout.
    git(&root, &["clone", "--quiet", ".", "target/other"])?;
    let other = root.join("target/other");
    fs::create_dir_all(other.join("target/ripr/reports"))?;
    fs::copy(root.join(LEDGER), other.join(LEDGER))?;
    ripr(&other, SAVED_PR)?;
    assert_eq!(read(&other, START_HERE)?["status"], "blocked");
    assert!(read(&other, START_HERE)?["commands"]["verify"].is_null());
    let Err(refusal) = ripr(&other, &validate) else {
        return Err("check accepted the ledger copied from another checkout".into());
    };
    assert!(
        refusal.contains("first-pr --check: the start-here packet is current but records the blocked state `wrong_root`"),
        "{refusal}"
    );
    assert!(git(&other, &["status", "--porcelain"])?.is_empty());
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn persisted_python_repair_skips_an_out_of_root_verify_cwd()
-> Result<(), Box<dyn std::error::Error>> {
    let root = fixture()?;
    let mut ledger = generate(&root)?;
    let valid = ledger["records"][0].clone();
    let mut first = valid.clone();
    let first_id = "gap:python:outside_verify_directory";
    first["canonical_gap_id"] = json!(first_id);
    first["gap_id"] = json!(format!("gap:pr:{first_id}"));
    first["anchor"]["dedupe_fingerprint"] = json!(first_id);
    first["verification_commands"] = json!(["pytest tests/test_other.py"]);
    first["verify_cwd"] = json!("..");
    ledger["records"] = json!([first, valid]);
    fs::write(root.join(LEDGER), serde_json::to_vec(&ledger)?)?;

    ripr(&root, SAVED_PR)?;
    let packet = read(&root, START_HERE)?;
    assert_eq!(packet["selected"]["state"], "top_gap");
    assert_eq!(packet["selected"]["gap_id"], valid["gap_id"]);
    assert_eq!(
        packet["selected"]["verify_command"],
        valid["verification_commands"][0]
    );
    let markdown = fs::read_to_string(root.join("target/ripr/reports/start-here.md"))?;
    assert!(!markdown.contains(first_id) && !markdown.contains("tests/test_other.py"));
    let mut validate = SAVED_PR.to_vec();
    validate.push("--check");
    ripr(&root, &validate)?;

    ledger["records"] = json!([first]);
    fs::write(root.join(LEDGER), serde_json::to_vec(&ledger)?)?;
    ripr(&root, SAVED_PR)?;
    let blocked = read(&root, START_HERE)?;
    assert_eq!(blocked["selected"]["state"], "blocked_artifact");
    assert!(blocked["commands"]["verify"].is_null());
    let Err(refusal) = ripr(&root, &validate) else {
        return Err("check accepted a ledger with no eligible Python repair".into());
    };
    assert!(
        refusal.contains("first-pr --check: the start-here packet is current but records the blocked state `missing_artifacts`"),
        "{refusal}"
    );
    assert!(git(&root, &["status", "--porcelain"])?.is_empty());
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn saved_direct_python_check_binds_input_and_test_bytes() -> Result<(), Box<dyn std::error::Error>>
{
    let root = fixture()?;
    generate(&root)?;
    let args = [
        "first-pr",
        "--root",
        ".",
        "--base",
        "HEAD~1",
        "--head",
        "HEAD",
        "--check-output",
        "target/check.json",
        "--gap-ledger",
        LEDGER,
    ];
    ripr(&root, &args)?;
    let mut check = args.to_vec();
    check.push("--check");
    ripr(&root, &check)?;
    let summary = || ci(&root, &["ci-summary", "--root", ".", "--full"], None);
    assert!(summary()?.contains("- Selected state: `top_gap`"));
    let input_path = root.join("target/check.json");
    let original = fs::read(&input_path)?;
    fs::write(&input_path, b"{}")?;
    let refusal = ripr(&root, &check)
        .err()
        .ok_or("check must refuse replaced check output")?;
    assert!(
        refusal.contains("first-pr --check: stale_evidence;"),
        "{refusal}"
    );
    assert!(summary()?.contains("#### First-run status\n- Status: `stale`"));
    fs::write(&input_path, &original)?;
    ripr(&root, &check)?;
    fs::write(root.join("tests/test_calculator.py"), super::STRONG)?;
    let refusal = ripr(&root, &check)
        .err()
        .ok_or("check must refuse edited tests")?;
    assert!(
        refusal.contains("first-pr --check: stale_evidence;"),
        "{refusal}"
    );
    assert!(summary()?.contains("#### First-run status\n- Status: `stale`"));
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
    let start = read(&root, "target/ripr/reports/start-here.json")?;
    let reason = start["selected"]["message"]
        .as_str()
        .ok_or("blocked packet reason")?;
    assert!(!reason.is_empty());
    assert!(panel.contains(reason), "{panel}");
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
    let action = first(&root)?;
    assert_eq!(action["status"], "actionable", "{action}");
    let verify = action["commands"]["verify"]
        .as_str()
        .ok_or("nested verify")?;
    if cfg!(windows) {
        // Windows keeps the root-relative route by design: the rooted
        // `(cd -P -- <dir> && ...)` form is POSIX shell syntax, so the
        // nested project's directory is not named (#14230, #16425).
        assert!(row["verify_cwd"].is_null(), "{ledger}");
        assert!(!verify.starts_with("(cd -P -- "), "{verify}");
        assert_eq!(Some(verify), row["verification_commands"][0].as_str());
        assert!(
            action["why"]
                .as_str()
                .is_none_or(|why| !why.contains("Git Bash on Windows"))
        );
    } else {
        assert_eq!(row["verify_cwd"], "py package", "{ledger}");
        assert!(verify.starts_with("(cd -P -- "), "{verify}");
        assert!(verify.contains("py package"), "{verify}");
        assert!(
            action["why"]
                .as_str()
                .is_some_and(|why| why.contains("Git Bash on Windows"))
        );
        assert_ne!(Some(verify), row["verification_commands"][0].as_str());
    }
    let mut invalid = ledger.clone();
    invalid["records"][0]["verify_cwd"] = json!("..");
    fs::write(root.join(LEDGER), serde_json::to_vec(&invalid)?)?;
    assert_ne!(first(&root)?["status"], "actionable");
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(feature = "lang-typescript")]
fn scoped_ledger(root: &Path, name: &str, file: &str) -> Result<(), Box<dyn std::error::Error>> {
    scoped_ledger_checked_as(root, root, name, file)
}
/// The check names the checkout as `check_root`; the ledger names it `.`.
#[cfg(feature = "lang-typescript")]
fn scoped_ledger_checked_as(
    root: &Path,
    check_root: &Path,
    name: &str,
    file: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let check = format!("target/{name}-check.json");
    fs::create_dir_all(root.join("target"))?;
    fs::write(
        root.join(&check),
        ripr(
            root,
            &[
                "check",
                "--root",
                text(check_root)?,
                "--base",
                "HEAD~1",
                "--committed",
                "--path",
                file,
                "--json",
            ],
        )?,
    )?;
    ripr(
        root,
        &[
            "reports",
            "gap-ledger",
            "--root",
            ".",
            "--check-output",
            &check,
            "--out",
            &format!("target/{name}.json"),
        ],
    )?;
    Ok(())
}
#[cfg(feature = "lang-typescript")]
fn moved_guidance(root: &Path, ledger: &str, base: &str) -> Result<(), String> {
    ripr(
        root,
        &[
            "review-comments",
            "--root",
            ".",
            "--base",
            base,
            "--head",
            "HEAD",
            "--gap-ledger",
            ledger,
            "--out",
            "target/moved.json",
        ],
    )?;
    Ok(())
}
#[cfg(feature = "lang-typescript")]
fn mixed_fixture() -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    mixed_fixture_checked_as(|root| Ok(root.to_path_buf()))
}
#[cfg(feature = "lang-typescript")]
fn mixed_fixture_checked_as(
    spell: impl Fn(&Path) -> std::io::Result<std::path::PathBuf>,
) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    let root = fixture()?;
    let check_root = spell(&root)?;
    let package = root.join("web/packages/price app");
    let template = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/typescript_vitest_renamed_import_off_boundary/input");
    for file in ["package.json", "src/price.ts", "test/price.test.ts"] {
        let dest = package.join(file);
        fs::create_dir_all(dest.parent().ok_or("missing package parent")?)?;
        fs::copy(template.join(file), dest)?;
    }
    let ts = package.join("src/price.ts");
    let boundary = fs::read_to_string(&ts)?;
    fs::write(&ts, boundary.replace("total >= 100", "total > 100"))?;
    fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled=['python','typescript']\n",
    )?;
    git(&root, &["add", "."])?;
    git(&root, &["commit", "-qm", "mixed fixture base"])?;
    fs::write(ts, boundary)?;
    let py = root.join("calculator.py");
    fs::write(
        &py,
        fs::read_to_string(&py)?.replace("total > 100", "total >= 100"),
    )?;
    git(&root, &["commit", "-qam", "change both boundaries"])?;
    scoped_ledger_checked_as(
        &root,
        &check_root,
        "ts",
        "web/packages/price app/src/price.ts",
    )?;
    scoped_ledger_checked_as(&root, &check_root, "py", "calculator.py")?;
    fs::rename(package, root.join("relocated"))?;
    moved_guidance(&root, "target/ts.json", "HEAD~1")?;
    Ok(root)
}
#[cfg(feature = "lang-typescript")]
#[test]
fn moved_typescript_package_does_not_hide_current_python_gap()
-> Result<(), Box<dyn std::error::Error>> {
    let root = mixed_fixture()?;
    let guidance = "target/moved.json";
    let ts_id = read(&root, "target/ts.json")?["records"][0]["canonical_gap_id"].clone();
    let py_id = read(&root, "target/py.json")?["records"][0]["canonical_gap_id"].clone();
    assert!(
        ts_id
            .as_str()
            .is_some_and(|id| id.starts_with("gap:typescript:"))
    );
    assert!(
        py_id
            .as_str()
            .is_some_and(|id| id.starts_with("gap:python:"))
    );
    let g = read(&root, guidance)?;
    assert_eq!(g["suppressed"][0]["canonical_gap_id"], ts_id);
    assert_eq!(
        g["suppressed"][0]["reason"],
        "unavailable_typescript_package_root"
    );
    let sample = |args: &[&str]| -> Result<(Value, String), Box<dyn std::error::Error>> {
        let mut opts = vec!["first-action", "--root", "."];
        opts.extend_from_slice(args);
        ripr(&root, &opts)?;
        Ok((
            read(&root, FIRST)?,
            ci(&root, &["ci-summary", "--root", ".", "--full"], None)?,
        ))
    };
    let moved = ["--pr-guidance", guidance];
    let mixed = ["--pr-guidance", guidance, "--gap-ledger", "target/py.json"];
    let same = ["--pr-guidance", guidance, "--gap-ledger", "target/ts.json"];
    for args in [&moved[..], &same] {
        let (a, panel) = sample(args)?;
        assert_eq!(a["selected"]["canonical_gap_id"], ts_id);
        assert_eq!(a["action_kind"], "refresh_evidence");
        assert!(a["commands"]["verify"].is_null());
        assert!(panel.contains("- Status: `stale`"));
        assert!(!panel.contains("vitest run"));
    }
    for args in [&["--gap-ledger", "target/py.json"][..], &mixed] {
        let (a, panel) = sample(args)?;
        assert_eq!(a["selected"]["canonical_gap_id"], py_id);
        assert_eq!(a["target"]["file"], "tests/test_calculator.py");
        assert!(panel.contains("- Status: `actionable`"));
        assert!(
            panel.contains(
                a["commands"]["verify"]
                    .as_str()
                    .ok_or("missing Python verify")?
            )
        );
    }
    fs::write(root.join("tests/test_calculator.py"), super::STRONG)?;
    let (stale, panel) = sample(&mixed)?;
    assert_eq!(stale["status"], "stale");
    assert!(stale["commands"]["verify"].is_null());
    assert!(panel.contains("- Status: `stale`"));
    assert!(!panel.contains("pytest"));
    fs::remove_dir_all(root)?;
    Ok(())
}

/// #19665: the check and the ledger can record one checkout under two names,
/// which is what a Windows short name such as `RUNNER~1` produces.
#[cfg(all(feature = "lang-typescript", unix))]
#[test]
fn mixed_guidance_accepts_a_check_made_through_a_symlink() -> Result<(), Box<dyn std::error::Error>>
{
    let root = mixed_fixture_checked_as(|root| {
        let alias = root.with_extension("alias");
        std::os::unix::fs::symlink(root, &alias)?;
        Ok(alias)
    })?;
    let ledger = read(&root, "target/ts.json")?;
    assert_ne!(ledger["input_root"], ledger["root"], "{ledger}");
    ripr(
        &root,
        &[
            "first-action",
            "--root",
            ".",
            "--pr-guidance",
            "target/moved.json",
            "--gap-ledger",
            "target/py.json",
        ],
    )?;
    let action = read(&root, FIRST)?;
    assert_eq!(action["status"], "actionable", "{action}");
    let expected = &read(&root, "target/py.json")?["records"][0]["canonical_gap_id"];
    assert_eq!(&action["selected"]["canonical_gap_id"], expected);
    fs::remove_file(root.with_extension("alias"))?;
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn mixed_selection_requires_the_original_typescript_ledger()
-> Result<(), Box<dyn std::error::Error>> {
    let root = mixed_fixture()?;
    let foreign = root.join("target/foreign");
    git(&root, &["clone", "-q", ".", text(&foreign)?])?;
    scoped_ledger(&foreign, "ts", "web/packages/price app/src/price.ts")?;
    let refusal = || -> Result<(), Box<dyn std::error::Error>> {
        ripr(
            &root,
            &[
                "first-action",
                "--root",
                ".",
                "--gap-ledger",
                "target/py.json",
                "--pr-guidance",
                "target/moved.json",
            ],
        )?;
        let a = read(&root, FIRST)?;
        assert_eq!(a["status"], "stale", "{a}");
        assert!(a["commands"]["verify"].is_null());
        Ok(())
    };
    fs::copy(
        foreign.join("target/ts.json"),
        root.join("target/copied.json"),
    )?;
    moved_guidance(&root, "target/copied.json", "HEAD~1")?;
    let foreign_guidance = read(&root, "target/moved.json")?;
    assert_eq!(
        foreign_guidance["run_receipt"]["head_sha"],
        read(&root, "target/py.json")?["check_output_provenance"]["head"]["commit"]
    );
    refusal()?;
    let mut truncated = read(&root, "target/ts.json")?;
    truncated["check_output_provenance"]["source_subject"]["files"]
        .as_array_mut()
        .ok_or("missing producer files")?
        .pop();
    fs::write(
        root.join("target/copied.json"),
        serde_json::to_vec(&truncated)?,
    )?;
    moved_guidance(&root, "target/copied.json", "HEAD~1")?;
    refusal()?;
    moved_guidance(&root, "target/ts.json", "HEAD~1")?;
    let mut wrong = read(&root, "target/moved.json")?;
    wrong["suppressed"][0]["canonical_gap_id"] =
        json!("gap:typescript:typescript_preview:deadbeef");
    wrong["suppressed"][0]["gap_id"] = json!("gap:pr:gap:typescript:typescript_preview:deadbeef");
    fs::write(root.join("target/moved.json"), serde_json::to_vec(&wrong)?)?;
    refusal()?;
    fs::remove_dir_all(root)?;
    Ok(())
}
#[cfg(feature = "lang-typescript")]
#[test]
fn saved_mixed_summary_rechecks_the_guidance_range() -> Result<(), Box<dyn std::error::Error>> {
    let root = mixed_fixture()?;
    ripr(
        &root,
        &[
            "first-action",
            "--root",
            ".",
            "--gap-ledger",
            "target/py.json",
            "--pr-guidance",
            "target/moved.json",
        ],
    )?;
    let a = read(&root, FIRST)?;
    let verify = a["commands"]["verify"]
        .as_str()
        .ok_or("missing Python command")?;
    let id = a["selected"]["canonical_gap_id"]
        .as_str()
        .ok_or("missing Python identity")?;
    assert!(ci(&root, &["ci-summary", "--root", ".", "--full"], None)?.contains(verify));
    fs::create_dir_all(root.join("target/ripr/review"))?;
    fs::copy(
        root.join("target/moved.json"),
        root.join("target/ripr/review/comments.json"),
    )?;
    ripr(&root, &["reports", "index", "--root", "."])?;
    let saved = fs::read(root.join(FIRST))?;
    moved_guidance(&root, "target/ts.json", "HEAD")?;
    let full = ci(&root, &["ci-summary", "--root", ".", "--full"], None)?;
    let compact = ci(&root, &["ci-summary", "--root", "."], None)?;
    assert!(full.contains("- Status: `stale`"));
    assert!(compact.contains("### Reports in the `ripr-reports` artifact"));
    assert!(
        compact
            .lines()
            .any(|line| line.contains("stale") && line.to_lowercase().contains("first"))
    );
    for page in [full, compact] {
        assert!(!page.contains(verify) && !page.contains(id));
    }
    assert_eq!(saved, fs::read(root.join(FIRST))?);
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn mixed_action_requires_complete_receipt_and_declared_root()
-> Result<(), Box<dyn std::error::Error>> {
    let root = mixed_fixture()?;
    let original = read(&root, "target/moved.json")?;
    let check = |doc: &Value| -> Result<(), Box<dyn std::error::Error>> {
        fs::write(root.join("target/moved.json"), serde_json::to_vec(doc)?)?;
        ripr(
            &root,
            &[
                "first-action",
                "--root",
                ".",
                "--gap-ledger",
                "target/py.json",
                "--pr-guidance",
                "target/moved.json",
            ],
        )?;
        let action = read(&root, FIRST)?;
        assert_eq!(action["status"], "stale", "{doc}");
        assert!(action["commands"]["verify"].is_null());
        assert!(
            !ci(&root, &["ci-summary", "--root", ".", "--full"], None)?
                .contains("python -m pytest")
        );
        Ok(())
    };
    for required in original["run_receipt"]
        .as_object()
        .ok_or("missing receipt")?
        .keys()
    {
        let mut doc = original.clone();
        doc["run_receipt"]
            .as_object_mut()
            .ok_or("missing receipt")?
            .remove(required);
        check(&doc)?;
    }
    for (key, value) in [
        ("atomic_write_status", json!("not_written")),
        ("completed_artifacts", json!([])),
        ("missing_artifacts", json!(["missing.json"])),
        ("active_phase", json!("artifact_io")),
    ] {
        let mut doc = original.clone();
        doc["run_receipt"][key] = value;
        check(&doc)?;
    }
    let mut doc = original;
    doc["root"] = json!(root.parent().ok_or("missing fixture parent")?);
    check(&doc)?;
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn saved_mixed_action_binds_guidance_file_bytes() -> Result<(), Box<dyn std::error::Error>> {
    use sha2::{Digest, Sha256};
    let root = mixed_fixture()?;
    let path = root.join("target/moved.json");
    let original = fs::read_to_string(&path)?;
    let create = || -> Result<Value, Box<dyn std::error::Error>> {
        ripr(
            &root,
            &[
                "first-action",
                "--root",
                ".",
                "--gap-ledger",
                "target/py.json",
                "--pr-guidance",
                "target/moved.json",
            ],
        )?;
        read(&root, FIRST)
    };
    fs::create_dir_all(root.join("target/ripr/review"))?;
    fs::copy(&path, root.join("target/ripr/review/comments.json"))?;
    ripr(&root, &["reports", "index", "--root", "."])?;
    let mut utf16 = vec![0xff, 0xfe];
    utf16.extend(original.encode_utf16().flat_map(u16::to_le_bytes));
    for bytes in [
        [b"\xef\xbb\xbf".as_slice(), original.as_bytes()].concat(),
        utf16,
    ] {
        fs::write(&path, &original)?;
        let packet = create()?;
        let verify = packet["commands"]["verify"]
            .as_str()
            .ok_or("missing verify")?;
        fs::write(&path, &bytes)?;
        let full = ci(&root, &["ci-summary", "--root", ".", "--full"], None)?;
        let compact = ci(&root, &["ci-summary", "--root", "."], None)?;
        assert!(full.contains("- Status: `stale`") && !full.contains(verify));
        assert!(
            compact.contains("Saved first action: stale")
                && !compact.contains("first-useful-action.md")
        );
        let regenerated = create()?;
        assert_eq!(
            regenerated["inputs"]["pr_guidance_sha256"],
            format!("sha256:{:x}", Sha256::digest(&bytes))
        );
        assert_eq!(regenerated["commands"]["verify"], verify);
        assert!(ci(&root, &["ci-summary", "--root", ".", "--full"], None)?.contains(verify));
        assert!(
            ci(&root, &["ci-summary", "--root", "."], None)?.contains("first-useful-action.md")
        );
    }
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn mixed_guidance_root_survives_a_change_of_directory() -> Result<(), Box<dyn std::error::Error>> {
    let root = mixed_fixture()?;
    let parent = root.parent().ok_or("missing fixture parent")?;
    let relative = root.strip_prefix(parent)?;
    let ledger = relative.join("target/ts.json");
    let guidance = root.join("target/moved.json");
    let python = root.join("target/py.json");
    ripr(
        parent,
        &[
            "review-comments",
            "--root",
            text(relative)?,
            "--base",
            "HEAD~1",
            "--head",
            "HEAD",
            "--gap-ledger",
            text(&ledger)?,
            "--out",
            text(&guidance)?,
        ],
    )?;
    let doc = read(&root, "target/moved.json")?;
    let declared = Path::new(doc["root"].as_str().ok_or("missing root")?);
    assert!(declared.is_absolute());
    assert_eq!(declared.canonicalize()?, root.canonicalize()?);
    let saved = root.join(FIRST);
    let markdown = saved.with_extension("md");
    let args = [
        "first-action",
        "--root",
        text(&root)?,
        "--gap-ledger",
        text(&python)?,
        "--pr-guidance",
        text(&guidance)?,
        "--out",
        text(&saved)?,
        "--out-md",
        text(&markdown)?,
    ];
    ripr(parent, &args)?;
    let action = read(&root, FIRST)?;
    let verify = action["commands"]["verify"]
        .as_str()
        .ok_or("missing Verify")?;
    let comments = root.join("target/ripr/review/comments.json");
    fs::create_dir_all(comments.parent().ok_or("missing comments parent")?)?;
    fs::copy(&guidance, comments)?;
    ripr(&root, &["reports", "index", "--root", "."])?;
    let original = fs::read(&saved)?;
    for cwd in [parent, root.as_path(), parent] {
        assert!(ci(cwd, &["ci-summary", "--root", text(&root)?, "--full"], None)?.contains(verify));
        let compact = ci(cwd, &["ci-summary", "--root", text(&root)?], None)?;
        assert!(compact.contains("### Reports in the `ripr-reports` artifact"));
        assert!(
            compact.contains("first-useful-action.md")
                && !compact.contains("Saved first action: stale")
        );
        assert_eq!(original, fs::read(&saved)?);
    }
    ripr(&root, &args)?;
    assert_eq!(read(&root, FIRST)?["commands"]["verify"], verify);
    for wrong in [relative, parent] {
        let mut changed = doc.clone();
        changed["root"] = json!(text(wrong)?);
        fs::write(&guidance, serde_json::to_vec(&changed)?)?;
        for cwd in [parent, root.as_path()] {
            ripr(cwd, &args)?;
            assert_eq!(read(&root, FIRST)?["status"], "stale");
        }
    }
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn explicit_ledger_binds_to_the_producer_directory() -> Result<(), Box<dyn std::error::Error>> {
    let root = mixed_fixture()?;
    let parent = root.parent().ok_or("missing parent")?;
    let named = root.strip_prefix(parent)?;
    let ts = root.join("target/ts.json");
    let guid = root.join("target/ripr/review/comments.json");
    let py = root.join("target/py.json");
    let expected = read(&root, "target/py.json")?["records"][0]["canonical_gap_id"].clone();
    for (cwd, relative) in [(parent, named), (root.as_path(), Path::new("."))] {
        let dotted_root = Path::new(".").join(relative);
        let relative_ts = ts.strip_prefix(cwd)?;
        let dotted_ts = Path::new(".").join(relative_ts);
        for declared in [relative, root.as_path(), dotted_root.as_path()] {
            for ledger in [relative_ts, ts.as_path(), dotted_ts.as_path()] {
                ripr(
                    cwd,
                    &[
                        "review-comments",
                        "--root",
                        text(declared)?,
                        "--base",
                        "HEAD~1",
                        "--head",
                        "HEAD",
                        "--gap-ledger",
                        text(ledger)?,
                    ],
                )?;
                let guidance = read(&root, "target/ripr/review/comments.json")?;
                let stored = guidance["inputs"]["gap_ledger"]
                    .as_str()
                    .ok_or("missing locator")?;
                assert_eq!(root.join(stored).canonicalize()?, ts.canonicalize()?);
                ripr(
                    &root,
                    &[
                        "first-action",
                        "--root",
                        ".",
                        "--pr-guidance",
                        text(&guid)?,
                        "--gap-ledger",
                        text(&py)?,
                    ],
                )?;
                let action = read(&root, FIRST)?;
                assert_eq!(
                    action["status"], "actionable",
                    "{cwd:?} {declared:?} {ledger:?}"
                );
                assert_eq!(action["selected"]["canonical_gap_id"], expected);
            }
        }
    }
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(target_os = "linux")]
#[path = "python_first_action/concurrency.rs"]
mod concurrency;

#[test]
fn interrupted_python_selection_recovery() -> Result<(), Box<dyn std::error::Error>> {
    const SAVED: &str = "target/ripr/reports/first-run-gap-decision-ledger.json";
    const EXPOSE: &str = "target/ripr/reports/repo-exposure.json";
    // Newly seeded, previously committed, and a new input replacing a
    // byte-distinct retained input must all survive an interrupted producer.
    for state in [
        "seed",
        "committed",
        "distinct",
        "edited",
        "stale",
        "before-rename",
        "edited-canonical",
    ] {
        let fixture = crate::owned_fixture()?;
        let root = fixture.path();
        git(root, &["update-ref", "refs/remotes/origin/main", "HEAD~1"])?;
        generate(root)?;
        let original = fs::read_to_string(root.join(LEDGER))?;
        let mut encoded = vec![0xff, 0xfe];
        encoded.extend(original.encode_utf16().flat_map(u16::to_le_bytes));
        fs::write(root.join(LEDGER), &encoded)?;
        fs::write(
            root.join(EXPOSE),
            ripr(
                root,
                &["check", "--root", ".", "--format", "repo-exposure-json"],
            )?,
        )?;
        let event = root.join("event.json");
        fs::write(&event, br#"{"repository":{"default_branch":"main"}}"#)?;
        let step = |name| {
            ci(
                root,
                &["ci-packet", "--step", name, "--root", ".", "--quiet"],
                Some(&event),
            )
        };
        if state != "seed" {
            step("Render RIPR gap decision ledger")?;
            assert_eq!(fs::read(root.join(SAVED))?, encoded);
        }
        if state == "distinct" {
            encoded.extend_from_slice(&[32, 0]);
            fs::write(root.join(LEDGER), &encoded)?;
        }
        let dir = root.join("bad-md");
        fs::create_dir(&dir)?;
        let abs = root.join(LEDGER);
        let perms = fs::metadata(&abs)?.permissions();
        if state == "before-rename" {
            let mut locked = perms.clone();
            locked.set_readonly(true);
            fs::set_permissions(&abs, locked)?;
        }
        let failed = crate::fixture_command(root, env!("CARGO_BIN_EXE_ripr"))
            .env("RIPR_PACKET_FIRST_RUN_LEDGER_BASE", "origin/main")
            .env("RIPR_GENERATED_AT", "unix_ms:17307")
            .args([
                "reports",
                "gap-ledger",
                "--repo-exposure",
                EXPOSE,
                "--out",
                text(&abs)?,
                "--out-md",
                text(&dir)?,
            ])
            .output()?;
        if state == "before-rename" {
            fs::set_permissions(&abs, perms)?;
        }
        assert_eq!(failed.status.code(), Some(2));
        assert_eq!(
            read(root, LEDGER)?["inputs"]["source_kind"],
            "repo_exposure"
        );
        assert!(step("Render RIPR first useful action")?.contains("publication interrupted"));
        assert!(step("Render RIPR first-pr start-here")?.contains("publication interrupted"));
        if state == "edited" {
            let mut changed = fs::read(root.join(SAVED))?;
            changed.extend_from_slice(&[32, 0]);
            fs::write(root.join(SAVED), changed)?;
        }
        if state == "edited-canonical" {
            let mut changed = fs::read(&abs)?;
            changed.push(b' ');
            fs::write(&abs, changed)?;
        }
        if state == "stale" {
            fs::write(root.join("tests/test_calculator.py"), super::STRONG)?;
        }
        step("Render RIPR gap decision ledger")?;
        step("Render RIPR first useful action")?;
        step("Render RIPR first-pr start-here")?;
        let expected = if matches!(state, "edited" | "stale" | "edited-canonical") {
            LEDGER
        } else {
            SAVED
        };
        for artifact in [FIRST, "target/ripr/reports/start-here.json"] {
            let doc = read(root, artifact)?;
            assert_eq!(doc["inputs"]["gap_ledger"], expected, "{state} {artifact}");
        }
        if expected == SAVED {
            assert_eq!(fs::read(root.join(SAVED))?, encoded);
            assert_eq!(read(root, FIRST)?["status"], "actionable");
        } else {
            assert!(read(root, FIRST)?["commands"]["verify"].is_null());
        }
    }
    Ok(())
}

#[test]
fn implicit_ledger_directory_keeps_guidance_route() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = crate::owned_fixture()?;
    let root = fixture.path();
    generate(root)?;
    let guidance = "target/ripr/review/comments.json";
    ripr(
        root,
        &[
            "review-comments",
            "--root",
            ".",
            "--base",
            "HEAD~1",
            "--head",
            "HEAD",
            "--gap-ledger",
            LEDGER,
            "--out",
            guidance,
        ],
    )?;
    ripr(root, &["first-action", "--pr-guidance", guidance])?;
    let expected = read(root, FIRST)?;
    fs::remove_file(root.join(FIRST))?;
    fs::remove_file(root.join(LEDGER))?;
    fs::create_dir(root.join(LEDGER))?;
    ci(
        root,
        &[
            "ci-packet",
            "--step",
            "Render RIPR first useful action",
            "--root",
            ".",
            "--quiet",
        ],
        None,
    )?;
    let actual = read(root, FIRST)?;
    assert!(actual["inputs"]["gap_ledger"].is_null());
    assert_eq!(actual["status"], expected["status"]);
    assert_eq!(actual["selected"], expected["selected"]);
    Ok(())
}

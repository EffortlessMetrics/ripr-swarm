//! The documented whole-repository baseline route, end to end: create it from
//! a check, fix a gap, shrink it with the same check (#21852).

#[path = "../common/published_schema.rs"]
mod published_schema;

use super::{
    assert_success, ignore_remove_dir_all, init_producer_fixture_repo, probe_command, run_git,
    unique_temp_workspace,
};
use serde_json::Value;
use std::path::Path;
use std::process::Output;

const CHECK_SCHEMA: &str = "schemas/ripr/check.schema.json";
const FIXED: &str =
    "gap:rust:src/lib.rs:discounted_total:predicate_boundary:predicate:amount==discount_threshold";
const OPEN: &str = "gap:rust:src/lib.rs:shipping:predicate_boundary:predicate:weight==30";

fn run(root: &Path, args: &[&str]) -> Result<Output, String> {
    probe_command(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("run ripr {args:?}: {error}"))
}

/// `ripr check --candidate-tree HEAD --format json > check.json`.
fn check(root: &Path) -> Result<Value, String> {
    let args = ["check", "--candidate-tree", "HEAD", "--format", "json"];
    let output = run(root, &args)?;
    assert_success(&output);
    std::fs::write(root.join("target/check.json"), &output.stdout)
        .map_err(|error| format!("write check.json: {error}"))?;
    serde_json::from_slice(&output.stdout).map_err(|error| format!("parse check.json: {error}"))
}

fn append(path: &Path, text: &str) -> Result<(), String> {
    let mut source = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    source.push_str(text);
    std::fs::write(path, source).map_err(|error| error.to_string())
}

fn commit(root: &Path) -> Result<(), String> {
    let identity = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
    let args = [&identity[..], &["commit", "-qam", "change"]].concat();
    run_git(root, &args).map_err(|error| error.to_string())
}

fn gap_ids(baseline: &Path) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(baseline).map_err(|error| error.to_string())?;
    let baseline: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    Ok(baseline["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry["identity"]["canonical_gap_id"].as_str()?.to_string()))
        .collect())
}

#[test]
fn a_whole_repository_baseline_shrinks_after_a_test_is_added() -> Result<(), String> {
    let root = unique_temp_workspace("baseline-whole-check");
    init_producer_fixture_repo(&root).map_err(|error| error.to_string())?;
    append(
        &root.join("src/lib.rs"),
        "\npub fn shipping(weight: i32) -> i32 {\n    if weight > 30 { 7 } else { 3 }\n}\n",
    )?;
    append(
        &root.join("tests/pricing.rs"),
        "\n#[test]\nfn shipping_prices() {\n    assert_eq!(boundary_gap_fixture::shipping(5), 3);\n    assert_eq!(boundary_gap_fixture::shipping(90), 7);\n}\n",
    )?;
    commit(&root)?;
    std::fs::create_dir_all(root.join("target")).map_err(|error| error.to_string())?;

    let before = check(&root)?;
    let schema = published_schema::read(CHECK_SCHEMA)?;
    published_schema::check(&before, &schema, &schema, "check")?;
    let build = before["subject"]["analyzer_version"].as_str();
    assert!(
        build.is_some_and(|build| build.starts_with(env!("CARGO_PKG_VERSION"))),
        "{}",
        before["subject"]
    );
    let baseline = root.join(".ripr/gate-baseline.json");
    let create = ["baseline", "create", "--from-check", "target/check.json"];
    assert_success(&run(&root, &create)?);
    for id in [FIXED, OPEN] {
        assert!(gap_ids(&baseline)?.iter().any(|gap| gap == id), "{id}");
    }
    let recorded = gap_ids(&baseline)?;

    let update = [
        "baseline",
        "update",
        "--baseline",
        ".ripr/gate-baseline.json",
        "--current",
        "target/check.json",
        "--remove-resolved",
    ];
    // Nothing was fixed yet, so nothing leaves.
    assert_success(&run(&root, &update)?);
    assert_eq!(gap_ids(&baseline)?, recorded);

    append(
        &root.join("tests/pricing.rs"),
        "\n#[test]\nfn at_threshold_discounts() {\n    assert_eq!(discounted_total(100, 100), 90);\n}\n",
    )?;
    commit(&root)?;
    check(&root)?;
    assert_success(&run(&root, &update)?);
    let remaining = gap_ids(&baseline)?;
    assert!(!remaining.iter().any(|gap| gap == FIXED), "{remaining:?}");
    assert!(remaining.iter().any(|gap| gap == OPEN), "{remaining:?}");

    // A gate decision is not evidence about these entries; the run says what is.
    std::fs::write(
        root.join("target/decision.json"),
        r#"{"schema_version":"0.1","status":"advisory","decisions":[]}"#,
    )
    .map_err(|error| error.to_string())?;
    let mut by_gate = update;
    by_gate[5] = "target/decision.json";
    let output = run(&root, &by_gate)?;
    assert_success(&output);
    assert_eq!(gap_ids(&baseline)?, remaining);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("pass `--current check.json`"), "{stderr}");

    ignore_remove_dir_all(&root);
    Ok(())
}

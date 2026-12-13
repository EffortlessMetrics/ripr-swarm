//! #16512: every ledger reader that interprets a stamped gap decision ledger
//! must refuse an unsupported `schema_version`, and the persisted output must
//! not carry fields read from the refused document.

use super::{
    assert_success, ignore_remove_dir_all, init_producer_fixture_repo, run_command,
    unique_temp_workspace, workspace_root,
};
use serde_json::Value;
use std::path::{Path, PathBuf};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

struct Fixture(PathBuf);

impl Fixture {
    fn new(label: &str) -> TestResult<Self> {
        let root = unique_temp_workspace(label);
        std::fs::create_dir_all(root.parent().ok_or("fixture needs parent")?)?;
        std::fs::create_dir(&root)?;
        let fixture = Self(root);
        init_producer_fixture_repo(&fixture.0)?;
        Ok(fixture)
    }

    fn cli(&self, args: &[&str]) -> TestResult<std::process::Output> {
        Ok(run_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&self.0),
            args,
        )?)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        ignore_remove_dir_all(&self.0);
    }
}

fn read_json(path: &Path) -> TestResult<Value> {
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

fn corpus() -> PathBuf {
    workspace_root().join("fixtures/gap-decision-ledger/corpus.json")
}

fn with_version(ledger: &Value, version: &str) -> Value {
    let mut ledger = ledger.clone();
    ledger["schema_version"] = Value::String(version.to_string());
    ledger
}

#[test]
fn first_pr_gap_ledger_refuses_an_unsupported_schema_version() -> TestResult {
    let fixture = Fixture::new("first-pr-ledger-schema")?;
    let supported: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/first_successful_pr/empty-diff/inputs/reports/gap-decision-ledger.json"
    ))?;
    assert_eq!(supported["schema_version"], "0.1");
    let root = fixture.0.display().to_string();
    let mut outcomes = Vec::new();
    for version in ["0.1", "0.2"] {
        let ledger = fixture.0.join(format!("ledger-{version}.json"));
        std::fs::write(&ledger, with_version(&supported, version).to_string())?;
        let out_dir = fixture.0.join(format!("out-{version}"));
        let output = fixture.cli(&[
            "first-pr",
            "--root",
            &root,
            "--base",
            "HEAD",
            "--head",
            "HEAD",
            "--out-dir",
            &out_dir.display().to_string(),
            "--gap-ledger",
            &ledger.display().to_string(),
        ])?;
        let packet = read_json(&out_dir.join("start-here.json"))?;
        outcomes.push((output, packet));
    }
    let (supported_output, supported_packet) = &outcomes[0];
    assert_success(supported_output);
    assert_eq!(
        supported_packet["status"], "no_action",
        "{supported_packet}"
    );

    let (_, future_packet) = &outcomes[1];
    assert_eq!(future_packet["status"], "blocked", "{future_packet}");
    assert!(
        future_packet.to_string().contains("[unsupported_schema]"),
        "the blocked packet must name the schema refusal: {future_packet}"
    );
    assert!(
        future_packet["selected"].get("records_total").is_none(),
        "no record count may be read from the refused ledger: {future_packet}"
    );
    Ok(())
}

#[test]
fn pr_summary_does_not_project_numbers_from_an_unsupported_ledger() -> TestResult {
    let fixture = Fixture::new("pr-summary-ledger-schema")?;
    let root = fixture.0.display().to_string();
    let reports = fixture.0.join("target/ripr/reports");
    std::fs::create_dir_all(&reports)?;
    let ledger_path = reports.join("gap-decision-ledger.json");
    let generated = fixture.cli(&[
        "reports",
        "gap-ledger",
        "--root",
        &root,
        "--records",
        &corpus().display().to_string(),
        "--out",
        &ledger_path.display().to_string(),
    ])?;
    assert_success(&generated);
    let supported = read_json(&ledger_path)?;
    assert_eq!(supported["schema_version"], "0.1");
    let record_count = supported["records"].as_array().map_or(0, Vec::len);
    assert!(record_count > 0, "the corpus ledger must carry records");

    let summary_path = reports.join("pr-evidence-summary.json");
    assert_success(&fixture.cli(&["pr-summary", "--root", &root])?);
    let supported_summary = read_json(&summary_path)?;
    assert!(
        supported_summary["gaps"]["total_actionable"]
            .as_u64()
            .is_some_and(|actionable| actionable > 0),
        "the supported control must project actionable gaps: {supported_summary}"
    );

    std::fs::write(&ledger_path, with_version(&supported, "0.2").to_string())?;
    std::fs::remove_file(&summary_path)?;
    let future = fixture.cli(&["pr-summary", "--root", &root])?;
    assert_success(&future);
    let future_summary = read_json(&summary_path)?;
    assert_ne!(
        future_summary["gaps"], supported_summary["gaps"],
        "an unsupported ledger must not feed numeric gap counts: {future_summary}"
    );
    assert!(
        !future_summary["gaps"]["total_actionable"]
            .as_u64()
            .is_some_and(|actionable| actionable > 0),
        "{future_summary}"
    );
    Ok(())
}

#[test]
fn reports_gap_ledger_records_refusal_does_not_copy_rejected_metadata() -> TestResult {
    let fixture = Fixture::new("records-ledger-schema")?;
    let root = fixture.0.display().to_string();
    let probe = |label: &str| serde_json::json!([{ "probe": label }]);
    let mut source = serde_json::json!({
        "schema_version": "0.2",
        "tool": "ripr",
        "kind": "gap_decision_ledger",
        "status": "advisory",
        "records": [],
    });
    source["analysis_outcome"] = serde_json::json!({"probe": "analysis_outcome"});
    source["run_limitations"] = probe("run_limitations");
    source["check_output_provenance"] = serde_json::json!({"probe": "check_output_provenance"});
    let source_path = fixture.0.join("source.json");

    let mut replaced = Vec::new();
    for version in ["0.1", "0.2"] {
        std::fs::write(&source_path, with_version(&source, version).to_string())?;
        let out = fixture.0.join(format!("ledger-{version}.json"));
        let output = fixture.cli(&[
            "reports",
            "gap-ledger",
            "--root",
            &root,
            "--records",
            &source_path.display().to_string(),
            "--out",
            &out.display().to_string(),
        ])?;
        replaced.push((output, read_json(&out)?));
    }

    let (supported_output, supported) = &replaced[0];
    assert_success(supported_output);
    assert_eq!(
        supported["analysis_outcome"]["probe"], "analysis_outcome",
        "the supported control round-trips its metadata: {supported}"
    );

    let (future_output, future) = &replaced[1];
    assert_eq!(future_output.status.code(), Some(2));
    assert_eq!(future["status"], "blocked", "{future}");
    assert_eq!(future["records"], serde_json::json!([]), "{future}");
    assert!(
        String::from_utf8_lossy(&future_output.stderr).contains("[unsupported_schema]")
            || future.to_string().contains("[unsupported_schema]"),
        "{future}"
    );
    let text = future.to_string();
    for member in [
        "analysis_outcome",
        "run_limitations",
        "check_output_provenance",
    ] {
        assert!(
            !text.contains(&format!("\"probe\":\"{member}\"")),
            "{member} must not be copied from the rejected envelope: {future}"
        );
    }
    Ok(())
}

/// A minimal stamped ledger whose single record is a repairable Rust gap, so a
/// reader that interprets it selects a first action / repair route.
fn repairable_ledger(version: &str) -> Value {
    serde_json::json!({
        "schema_version": version,
        "tool": "ripr",
        "kind": "gap_decision_ledger",
        "status": "advisory",
        "records": [{
            "gap_id": "gap:pr:pricing",
            "source_currentness": "candidate_current",
            "canonical_gap_id": "gap:rust:pricing",
            "kind": "MissingBoundaryAssertion",
            "language": "rust",
            "language_status": "stable",
            "scope": "pr_local",
            "evidence_class": "predicate_boundary",
            "gap_state": "actionable",
            "policy_state": "new",
            "repairability": "repairable",
            "anchor": {"file": "src/pricing.rs", "line": 42, "owner": "pricing::discount"},
            "repair_route": {
                "route_kind": "AddBoundaryAssertion",
                "target_file": "tests/pricing.rs",
                "assertion_shape": "assert_eq!(discount(100, 100), 90)",
                "changed_behavior": "amount == threshold"
            },
            "verification_commands": ["cargo xtask fixtures boundary_gap"],
            "receipt_command": "ripr outcome --before b.json --after a.json --out r.json"
        }]
    })
}

#[test]
fn first_action_does_not_select_from_an_unsupported_ledger() -> TestResult {
    let fixture = Fixture::new("first-action-ledger-schema")?;
    let root = fixture.0.display().to_string();
    let mut outcomes = Vec::new();
    for version in ["0.1", "0.2", "missing"] {
        let ledger = fixture.0.join(format!("ledger-{version}.json"));
        let mut document = repairable_ledger(version);
        if version == "missing" {
            // A stamped ledger kind with no schema_version is refused too.
            if let Some(object) = document.as_object_mut() {
                object.remove("schema_version");
            }
        }
        std::fs::write(&ledger, document.to_string())?;
        let out = fixture.0.join(format!("first-action-{version}.json"));
        let output = fixture.cli(&[
            "first-action",
            "--root",
            &root,
            "--gap-ledger",
            &ledger.display().to_string(),
            "--out",
            &out.display().to_string(),
        ])?;
        outcomes.push((output, read_json(&out)?));
    }
    let (supported_output, supported) = &outcomes[0];
    assert_success(supported_output);
    assert_eq!(supported["selected"]["source"], "gap_ledger", "{supported}");

    for (_, future) in &outcomes[1..] {
        assert_ne!(
            future["selected"]["source"], "gap_ledger",
            "an unsupported ledger must not select a first action: {future}"
        );
        assert_ne!(future["status"], "actionable", "{future}");
        assert!(
            future.to_string().contains("[unsupported_schema]"),
            "the report must carry the schema refusal warning: {future}"
        );
        assert!(
            !future.to_string().contains("AddBoundaryAssertion"),
            "no field may be projected from the refused ledger: {future}"
        );
    }
    Ok(())
}

#[test]
fn pr_ledger_record_does_not_route_from_an_unsupported_ledger() -> TestResult {
    let fixture = Fixture::new("pr-ledger-ledger-schema")?;
    let mut outcomes = Vec::new();
    for version in ["0.1", "0.2"] {
        let ledger = fixture.0.join(format!("ledger-{version}.json"));
        std::fs::write(&ledger, repairable_ledger(version).to_string())?;
        let out = fixture.0.join(format!("pr-ledger-{version}.json"));
        let output = fixture.cli(&[
            "pr-ledger",
            "record",
            "--pr-number",
            "1",
            "--base",
            "HEAD",
            "--head",
            "HEAD",
            "--gap-ledger",
            &ledger.display().to_string(),
            "--out",
            &out.display().to_string(),
        ])?;
        outcomes.push((output, read_json(&out)?));
    }
    let (supported_output, supported) = &outcomes[0];
    assert_success(supported_output);
    assert_eq!(
        supported["top_repair_route"]["source"], "gap_decision_ledger",
        "{supported}"
    );

    let (_, future) = &outcomes[1];
    assert!(
        future["top_repair_route"].is_null(),
        "an unsupported ledger must not populate top_repair_route: {future}"
    );
    assert!(
        future.to_string().contains("[unsupported_schema]"),
        "the ledger must carry the schema refusal warning: {future}"
    );
    assert!(
        !future.to_string().contains("AddBoundaryAssertion"),
        "no field may be projected from the refused ledger: {future}"
    );
    Ok(())
}

//! The published PR evidence ledger schema, checked against records the real
//! command wrote.
//!
//! `schemas/ripr/pr-evidence-ledger.schema.json` describes the record
//! `ripr pr-ledger record` writes to `--out`, and each `--out-jsonl` line
//! (#17458). The runs use the committed `pr-evidence-ledger/mixed` inputs
//! (gate, baseline delta, RIPR Zero status, PR guidance, agent receipt and
//! history), a gap decision ledger, coverage and recommendation-calibration
//! inputs written here, and inputs that fail to parse. Every run's record is
//! validated, and the runs are checked to reach each of the five route
//! sources, each count source, coverage state and status the schema
//! distinguishes.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/published_schema.rs"]
mod published_schema;

const LEDGER_SCHEMA: &str = "schemas/ripr/pr-evidence-ledger.schema.json";
const MIXED: &str = "fixtures/boundary_gap/expected/pr-evidence-ledger/mixed";
const MIXED_INPUTS: &[&str] = &[
    "gate-decision.json",
    "baseline-debt-delta.json",
    "ripr-zero-status.json",
    "comments.json",
    "agent-receipt.json",
    "history.jsonl",
];
const GAP_LEDGER: &str =
    "fixtures/first_successful_pr/boundary-gap/inputs/reports/gap-decision-ledger.json";

static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn repo_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

/// A scratch directory holding copies of the mixed inputs, the gap ledger
/// and the hand-written inputs under `in/`.
fn workspace(label: &str) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-pr-ledger-schema-{label}-{}-{stamp}-{}",
        std::process::id(),
        FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let inputs = root.join("in");
    std::fs::create_dir_all(&inputs).map_err(|error| format!("create inputs: {error}"))?;
    for name in MIXED_INPUTS {
        std::fs::copy(repo_path(&format!("{MIXED}/{name}")), inputs.join(name))
            .map_err(|error| format!("copy {name}: {error}"))?;
    }
    std::fs::copy(repo_path(GAP_LEDGER), inputs.join("gap-ledger.json"))
        .map_err(|error| format!("copy gap ledger: {error}"))?;
    let written = [
        (
            "coverage.json",
            r#"{"quadrants":{"covered_with_ripr_gap":2,"uncovered_without_ripr_gap":1},"coverage_delta_percent":0,"ripr_visible_unresolved_delta":-1}"#,
        ),
        ("coverage-empty.json", "{}"),
        (
            "calibration.json",
            r#"{"recommendations":[{"seam_id":"a","static_movement":{"state":"improved","source":"agent_receipt"}},{"seam_id":"b","static_movement":{"state":"regressed"}},{"seam_id":"c","static_movement":{"state":"unknown"}}]}"#,
        ),
        ("broken.json", "{not json"),
        ("empty-history.jsonl", "\n"),
    ];
    for (name, text) in written {
        std::fs::write(inputs.join(name), text)
            .map_err(|error| format!("write {name}: {error}"))?;
    }
    Ok(root)
}

/// Run `ripr pr-ledger record` in `root` and read back `--out` and, when
/// written, the one `--out-jsonl` line.
fn record(root: &Path, label: &str, args: &[&str]) -> Result<Vec<(String, Value)>, String> {
    let out = format!("{label}.json");
    let jsonl = format!("{label}.jsonl");
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["pr-ledger", "record"])
        .args(args)
        // The scratch directory is not a repository, so pin it as the root
        // that `--out` paths anchor to (#18180).
        .args(["--root", "."])
        .args(["--out", &out, "--out-md", &format!("{label}.md")])
        .args(["--out-jsonl", &jsonl])
        .current_dir(root)
        .output()
        .map_err(|error| format!("spawn pr-ledger record {args:?}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "pr-ledger record {args:?} exited {:?}\nstderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let read = |name: &str| {
        std::fs::read_to_string(root.join(name)).map_err(|error| format!("read {name}: {error}"))
    };
    let document: Value = serde_json::from_str(&read(&out)?)
        .map_err(|error| format!("{label} --out is not JSON: {error}"))?;
    let lines = read(&jsonl)?;
    let mut records = vec![(label.to_string(), document)];
    for line in lines.lines() {
        records.push((
            format!("{label} --out-jsonl"),
            serde_json::from_str(line)
                .map_err(|error| format!("{label} --out-jsonl line is not JSON: {error}"))?,
        ));
    }
    if records.len() != 2 {
        return Err(format!(
            "{label}: expected one --out-jsonl line, read {}",
            records.len() - 1
        ));
    }
    Ok(records)
}

/// The records of every run, labelled.
fn recorded_ledgers() -> Result<Vec<(String, Value)>, String> {
    let root = workspace("forms")?;
    let collected = (|| {
        let mut documents = Vec::new();
        let runs: [(&str, &[&str]); 8] = [
            (
                "mixed",
                &[
                    "--pr-number",
                    "123",
                    "--base",
                    "base",
                    "--head",
                    "head",
                    "--label",
                    "ripr-waive",
                    "--gate",
                    "in/gate-decision.json",
                    "--baseline-delta",
                    "in/baseline-debt-delta.json",
                    "--zero-status",
                    "in/ripr-zero-status.json",
                    "--pr-guidance",
                    "in/comments.json",
                    "--agent-receipt",
                    "in/agent-receipt.json",
                    "--history",
                    "in/history.jsonl",
                ],
            ),
            (
                "gap-ledger",
                &[
                    "--pr-number",
                    "local-7",
                    "--base",
                    "main",
                    "--head",
                    "HEAD",
                    "--gap-ledger",
                    "in/gap-ledger.json",
                    "--coverage",
                    "in/coverage.json",
                    "--recommendation-calibration",
                    "in/calibration.json",
                ],
            ),
            (
                "zero-status",
                &[
                    "--pr-number",
                    "8",
                    "--base",
                    "main",
                    "--head",
                    "HEAD",
                    "--zero-status",
                    "in/ripr-zero-status.json",
                    "--history",
                    "in/empty-history.jsonl",
                ],
            ),
            (
                "pr-guidance",
                &[
                    "--pr-number",
                    "8",
                    "--base",
                    "main",
                    "--head",
                    "HEAD",
                    "--pr-guidance",
                    "in/comments.json",
                ],
            ),
            (
                "gate",
                &[
                    "--pr-number",
                    "10",
                    "--base",
                    "main",
                    "--head",
                    "HEAD",
                    "--gate",
                    "in/gate-decision.json",
                ],
            ),
            (
                "baseline-delta",
                &[
                    "--pr-number",
                    "11",
                    "--base",
                    "main",
                    "--head",
                    "HEAD",
                    "--baseline-delta",
                    "in/baseline-debt-delta.json",
                ],
            ),
            (
                "unparsable gate",
                &[
                    "--pr-number",
                    "9",
                    "--base",
                    "main",
                    "--head",
                    "HEAD",
                    "--gate",
                    "in/broken.json",
                    "--coverage",
                    "in/coverage-empty.json",
                ],
            ),
            (
                "unreadable inputs",
                &[
                    "--pr-number",
                    "12",
                    "--base",
                    "main",
                    "--head",
                    "HEAD",
                    "--gate",
                    "in/nope.json",
                    "--agent-receipt",
                    "in/nope.json",
                    "--coverage",
                    "in/nope.json",
                    "--history",
                    "in/nope.jsonl",
                ],
            ),
        ];
        for (label, args) in runs {
            documents.extend(record(&root, &label.replace(' ', "-"), args)?);
        }
        Ok(documents)
    })();
    let _ = std::fs::remove_dir_all(&root);
    collected
}

fn conforms(document: &Value, schema: &Value) -> Result<(), String> {
    published_schema::check(document, schema, schema, "ledger")
}

/// Mutate a copy of `original` and require the schema to refuse it at
/// `location`. A dotted location must be followed by `:` so a prefix of a
/// longer field name cannot match.
fn rejects(
    original: &Value,
    schema: &Value,
    label: &str,
    location: &str,
    mutate: fn(&mut Value),
) -> Result<(), String> {
    let mut document = original.clone();
    mutate(&mut document);
    if &document == original {
        return Err(format!("{label}: the mutation changed nothing"));
    }
    match conforms(&document, schema) {
        Ok(()) => Err(format!(
            "the published ledger schema accepted a document the contract forbids: {label}"
        )),
        Err(error)
            if error.contains(&format!("{location}:"))
                || (location.starts_with('`') && error.contains(location)) =>
        {
            println!("rejected as expected ({label}): {error}");
            Ok(())
        }
        Err(error) => Err(format!(
            "{label}: rejected, but not at `{location}`: {error}"
        )),
    }
}

#[test]
fn the_checker_covers_every_keyword_the_ledger_schema_uses() -> Result<(), String> {
    let schema = published_schema::read(LEDGER_SCHEMA)?;
    let ignored = published_schema::unsupported_keywords(&schema);
    if ignored.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the conformance checker ignores these keywords of {LEDGER_SCHEMA}, so it would under-check the schema: {ignored:?}"
        ))
    }
}

/// Every recorded ledger validates, and the runs reach each value the schema
/// distinguishes.
#[test]
fn recorded_pr_evidence_ledgers_conform_to_the_published_schema() -> Result<(), String> {
    let schema = published_schema::read(LEDGER_SCHEMA)?;
    let documents = recorded_ledgers()?;
    for (label, document) in &documents {
        conforms(document, &schema).map_err(|error| format!("{label}: {error}"))?;
    }
    let seen = |pointer: &str| -> Vec<String> {
        let mut values: Vec<String> = documents
            .iter()
            .filter_map(|(_, document)| document.pointer(pointer))
            .map(|value| {
                value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_string)
            })
            .collect();
        values.sort();
        values.dedup();
        values
    };
    let expectations: [(&str, &[&str]); 6] = [
        ("/status", &["advisory", "incomplete"]),
        (
            "/movement/count_source",
            &["baseline_delta", "not_measured", "ripr_zero_status"],
        ),
        (
            "/coverage_grip_frontier/status",
            &["available", "not_available", "unsupported"],
        ),
        (
            "/top_repair_route/source",
            &[
                "baseline_debt_delta",
                "gap_decision_ledger",
                "gate_decision",
                "pr_guidance",
                "ripr_zero_status",
            ],
        ),
        ("/history/trend", &["improving", "unknown"]),
        ("/repair_receipts/1/source", &["recommendation_calibration"]),
    ];
    for (pointer, expected) in expectations {
        let values = seen(pointer);
        if values != expected {
            return Err(format!(
                "the recorded ledgers cover {pointer} = {values:?}, expected {expected:?}"
            ));
        }
    }
    let any = |test: fn(&Value) -> bool| documents.iter().any(|(_, document)| test(document));
    let reached: [(&str, bool); 5] = [
        (
            "a waiver",
            any(|doc| {
                doc["waivers"]
                    .as_array()
                    .is_some_and(|rows| !rows.is_empty())
            }),
        ),
        (
            "a suppression",
            any(|doc| {
                doc["suppressions"]
                    .as_array()
                    .is_some_and(|rows| !rows.is_empty())
            }),
        ),
        (
            "an integer PR number",
            any(|doc| doc["pr"]["number"].is_u64()),
        ),
        (
            "a string PR number",
            any(|doc| doc["pr"]["number"].is_string()),
        ),
        (
            "the gap ledger input member",
            any(|doc| doc["inputs"].get("gap_decision_ledger").is_some()),
        ),
    ];
    for (form, was_reached) in reached {
        if !was_reached {
            return Err(format!("no recorded ledger reached {form}"));
        }
    }
    Ok(())
}

/// The negative experiment: the schema rejects a real record once one
/// contract term is broken.
#[test]
fn published_ledger_schema_rejects_documents_it_forbids() -> Result<(), String> {
    type Case = (&'static str, &'static str, fn(&mut Value));
    let schema = published_schema::read(LEDGER_SCHEMA)?;
    let documents = recorded_ledgers()?;
    let find = |label: &str| {
        documents
            .iter()
            .find(|(name, _)| name == label)
            .map(|(_, document)| document)
            .ok_or_else(|| format!("no `{label}` record"))
    };
    let mixed = find("mixed")?;
    let mixed_cases: [Case; 12] = [
        ("unknown field", "`verdict`", |doc| {
            doc["verdict"] = json!("ok")
        }),
        ("another kind", "ledger.kind", |doc| {
            doc["kind"] = json!("gap_decision_ledger")
        }),
        ("another version", "ledger.schema_version", |doc| {
            doc["schema_version"] = json!("0.2")
        }),
        ("a missing field", "`limits_note`", |doc| {
            if let Some(object) = doc.as_object_mut() {
                object.remove("limits_note");
            }
        }),
        ("a passing status", "ledger.status", |doc| {
            doc["status"] = json!("pass")
        }),
        (
            "a pass/fail authority other than the gate",
            "ledger.gate.pass_fail_authority",
            |doc| doc["gate"]["pass_fail_authority"] = json!("ripr pr-ledger"),
        ),
        ("a negative count", "ledger.movement.suppressed", |doc| {
            doc["movement"]["suppressed"] = json!(-1)
        }),
        (
            "a waiver no longer visible",
            "ledger.waivers[0].still_visible",
            |doc| doc["waivers"][0]["still_visible"] = json!(false),
        ),
        (
            "a waiver with no PR age",
            "ledger.waivers[0].age_prs",
            |doc| doc["waivers"][0]["age_prs"] = json!(0),
        ),
        (
            "an agent-receipt row whose movement source is not the receipt",
            "ledger.repair_receipts[0].static_movement.source",
            |doc| doc["repair_receipts"][0]["static_movement"]["source"] = json!("history"),
        ),
        ("a repeated label", "ledger.pr.labels[1]", |doc| {
            doc["pr"]["labels"] = json!(["ripr-waive", "ripr-waive"])
        }),
        (
            "a route from an unknown source",
            "ledger.top_repair_route.source",
            |doc| doc["top_repair_route"]["source"] = json!("first_pr"),
        ),
    ];
    for (label, location, mutate) in mixed_cases {
        rejects(mixed, &schema, label, location, mutate)?;
    }
    rejects(
        mixed,
        &schema,
        "an unknown trend over recorded history",
        "ledger.history.trend",
        |doc| doc["history"]["trend"] = json!("unknown"),
    )?;
    let unmeasured = find("pr-guidance")?;
    let unmeasured_cases: [Case; 7] = [
        (
            "an unmeasured RIPR Zero state",
            "ledger.movement.ripr_zero_state",
            |doc| doc["movement"]["ripr_zero_state"] = json!("not_yet"),
        ),
        (
            "a RIPR Zero count source without that input",
            "ledger.inputs.ripr_zero_status",
            |doc| doc["movement"]["count_source"] = json!("ripr_zero_status"),
        ),
        (
            "a repair receipt without a receipt input",
            "ledger.repair_receipts",
            |doc| {
                doc["repair_receipts"] = json!([{
                    "source": "agent_receipt", "canonical_gap_id": null, "seam_id": "s",
                    "receipt_state": "receipt_found",
                    "static_movement": {"state": "improved", "source": "agent_receipt", "artifact": "r.json"},
                    "focused_test": null, "receipt": "r.json"
                }])
            },
        ),
        (
            "an unmeasured count that is not zero",
            "ledger.movement.baseline_still_present",
            |doc| doc["movement"]["baseline_still_present"] = json!(2),
        ),
        (
            "a gate decision without a gate input",
            "ledger.gate.decision",
            |doc| doc["gate"]["decision"] = json!("pass"),
        ),
        (
            "coverage without a coverage input",
            "ledger.coverage_grip_frontier.status",
            |doc| doc["coverage_grip_frontier"]["status"] = json!("available"),
        ),
        ("history without a history input", "ledger.history", |doc| {
            doc["history"] = json!({
                "source": "h.jsonl", "records": 0, "waiver_age_max_days": 0,
                "baseline_resolved_total": 0, "new_policy_eligible_total": 0,
                "trend": "unknown"
            })
        }),
    ];
    for (label, location, mutate) in unmeasured_cases {
        rejects(unmeasured, &schema, label, location, mutate)?;
    }
    let calibrated = find("gap-ledger")?;
    rejects(
        calibrated,
        &schema,
        "an unknown lifecycle state on a calibration row",
        "ledger.repair_receipts[1].receipt_state",
        |doc| doc["repair_receipts"][1]["receipt_state"] = json!("receipt_verified"),
    )?;
    rejects(
        calibrated,
        &schema,
        "a calibration row whose lifecycle state disagrees with its movement",
        "ledger.repair_receipts[1].receipt_state",
        |doc| doc["repair_receipts"][1]["receipt_state"] = json!("receipt_movement_improved"),
    )?;
    let incomplete = find("unparsable-gate")?;
    rejects(
        incomplete,
        &schema,
        "a repair route on an incomplete record",
        "ledger.top_repair_route",
        |doc| doc["top_repair_route"] = json!({"source": "pr_guidance"}),
    )?;
    let empty_history = find("zero-status")?;
    rejects(
        empty_history,
        &schema,
        "a trend from no history records",
        "ledger.history.trend",
        |doc| doc["history"]["trend"] = json!("stable"),
    )?;
    Ok(())
}

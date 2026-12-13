//! `ripr reports gap-ledger` summary buckets partition `records_total` (#16533).
//!
//! Every record lands in exactly one of `repairable_total`,
//! `static_limitation_total`, `no_action_total`, `missing_artifact_total` or
//! `unknown_total`, in the JSON summary and the Markdown Summary line alike.
//! The two singleton fixtures that once failed (a missing-artifact record that
//! counted twice and a needs-human-design record that counted zero times) are
//! pinned beside a supported control and the whole corpus.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const BUCKETS: [&str; 5] = [
    "repairable_total",
    "static_limitation_total",
    "no_action_total",
    "missing_artifact_total",
    "unknown_total",
];

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn work_dir(label: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-gap-buckets-{label}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
    Ok(dir)
}

fn corpus_records() -> Result<Vec<(String, Value)>, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/gap-decision-ledger/corpus.json");
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    let corpus: Value =
        serde_json::from_str(&text).map_err(|error| format!("parse corpus: {error}"))?;
    let cases = corpus["cases"]
        .as_array()
        .ok_or("corpus has no cases array")?;
    cases
        .iter()
        .map(|case| {
            let id = case["id"].as_str().ok_or("case without id")?.to_string();
            let record = case
                .get("expected_gap_record")
                .cloned()
                .ok_or_else(|| format!("case {id} has no expected_gap_record"))?;
            Ok((id, record))
        })
        .collect()
}

/// Runs `ripr reports gap-ledger --records` over `input`; returns the parsed
/// JSON report and the Markdown text.
fn run_ledger(label: &str, input: &Value) -> Result<(Value, String), String> {
    let dir = work_dir(label)?;
    let records = dir.join("input.json");
    let (json_out, md_out) = (dir.join("ledger.json"), dir.join("ledger.md"));
    std::fs::write(&records, input.to_string()).map_err(|error| format!("write input: {error}"))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["reports", "gap-ledger", "--records"])
        .arg(&records)
        .arg("--out")
        .arg(&json_out)
        .arg("--out-md")
        .arg(&md_out)
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report =
        std::fs::read_to_string(&json_out).map_err(|error| format!("read json: {error}"))?;
    let markdown = std::fs::read_to_string(&md_out).map_err(|error| format!("read md: {error}"))?;
    let report = serde_json::from_str(&report).map_err(|error| format!("parse report: {error}"))?;
    Ok((report, markdown))
}

fn bucket(summary: &Value, key: &str) -> Result<u64, String> {
    summary[key]
        .as_u64()
        .ok_or_else(|| format!("summary.{key} is not a number: {summary}"))
}

/// Asserts the five buckets sum to `records_total` and that the Markdown
/// Summary line prints the same counts; returns the bucket totals.
fn assert_partition(report: &Value, markdown: &str, records: usize) -> Result<Vec<u64>, String> {
    let summary = &report["summary"];
    let total = bucket(summary, "records_total")?;
    if total != records as u64 || report["records"].as_array().map(Vec::len) != Some(records) {
        return Err(format!(
            "records_total {total} does not match {records} input records"
        ));
    }
    let counts = BUCKETS
        .iter()
        .map(|key| bucket(summary, key))
        .collect::<Result<Vec<_>, _>>()?;
    let sum: u64 = counts.iter().sum();
    if sum != total {
        return Err(format!(
            "buckets sum to {sum}, records_total is {total}: {summary}"
        ));
    }
    let line = format!(
        "- Repairable: `{}`; static limitations: `{}`; no action: `{}`; missing artifacts: `{}`; unknown: `{}`\n",
        counts[0], counts[1], counts[2], counts[3], counts[4]
    );
    if !markdown.contains(&line) {
        return Err(format!("markdown Summary lacks {line:?}:\n{markdown}"));
    }
    Ok(counts)
}

fn singleton(id: &str) -> Result<(Vec<u64>, Value), String> {
    let record = corpus_records()?
        .into_iter()
        .find(|(case, _)| case == id)
        .map(|(_, record)| record)
        .ok_or_else(|| format!("corpus has no case {id}"))?;
    let (report, markdown) = run_ledger(id, &json!({ "records": [record] }))?;
    let counts = assert_partition(&report, &markdown, 1)?;
    Ok((counts, report))
}

#[test]
fn missing_artifact_singleton_counts_once_as_missing_artifact() -> Result<(), String> {
    let (counts, _) = singleton("missing_artifact_warning_regeneration")?;
    assert_eq!(counts, vec![0, 0, 0, 1, 0]);
    Ok(())
}

#[test]
fn needs_human_design_singleton_counts_once_as_unknown() -> Result<(), String> {
    let (counts, _) = singleton("acknowledged_gap_not_gate")?;
    assert_eq!(counts, vec![0, 0, 0, 0, 1]);
    Ok(())
}

#[test]
fn supported_singletons_keep_their_named_bucket() -> Result<(), String> {
    let mut seen_repairable = false;
    for (id, record) in corpus_records()? {
        let (report, markdown) = run_ledger(&id, &json!({ "records": [record.clone()] }))?;
        let counts = assert_partition(&report, &markdown, 1)?;
        if record["kind"] == "MissingBoundaryAssertion"
            && record["repairability"] == "repairable"
            && record["scope"] == "pr_local"
        {
            assert_eq!(counts, vec![1, 0, 0, 0, 0], "{id}");
            seen_repairable = true;
        }
        if record["kind"] == "StaticLimitation" {
            assert_eq!(counts, vec![0, 1, 0, 0, 0], "{id}");
        }
        if record["kind"] == "NoActionAlreadyObserved" {
            assert_eq!(counts, vec![0, 0, 1, 0, 0], "{id}");
        }
    }
    assert!(seen_repairable, "corpus lost its repairable control");
    Ok(())
}

#[test]
fn whole_corpus_partitions_records_total() -> Result<(), String> {
    let records: Vec<Value> = corpus_records()?
        .into_iter()
        .map(|(_, record)| record)
        .collect();
    let (report, markdown) = run_ledger("corpus", &json!({ "records": records }))?;
    let counts = assert_partition(&report, &markdown, records.len())?;
    assert_eq!(counts.iter().sum::<u64>(), records.len() as u64);
    // The corpus carries unknown-class records, so the residual is non-zero.
    assert!(counts[4] >= 2, "unknown bucket: {counts:?}");
    Ok(())
}

#[test]
fn saved_ledger_without_unknown_total_is_read_and_recomputed() -> Result<(), String> {
    let records: Vec<Value> = corpus_records()?
        .into_iter()
        .map(|(_, record)| record)
        .collect();
    // A ledger written before `unknown_total` existed: it carries a stale
    // four-bucket summary, which the reader ignores in favor of its records.
    let legacy = json!({
        "schema_version": "0.1",
        "kind": "gap_decision_ledger",
        "summary": {
            "records_total": records.len(),
            "repairable_total": 0,
            "static_limitation_total": 0,
            "no_action_total": 0,
            "missing_artifact_total": 0
        },
        "records": records,
    });
    let (report, markdown) = run_ledger("legacy", &legacy)?;
    assert_partition(&report, &markdown, records.len())?;
    assert!(report["summary"]["unknown_total"].is_u64());
    Ok(())
}

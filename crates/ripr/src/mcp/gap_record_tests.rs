#![cfg(not(ripr_lib_test_skip = "mcp"))]
//! A cut gap record is read back whole by digest (#1698, #1899), through the
//! real tool owner: reassembly, refusal of another snapshot's cursor, and no
//! change for a record that was never cut.

use super::*;
use crate::domain::{Finding, RelatedTest, ValueContext, ValueFact};
use serde_json::json;

fn related_row(index: usize) -> Result<RelatedTest, String> {
    let mut row = gaps::test_finding()?
        .related_tests
        .into_iter()
        .next()
        .ok_or("the fixture finding lost its related test")?;
    row.name = format!("case_{index}");
    row.line = 40 + index * 100;
    // Characters JSON escapes, and one that chunking must not split.
    row.oracle = Some(format!(
        "assert_eq!(f(\"\\é{}\"), {index})",
        "ü".repeat(200)
    ));
    Ok(row)
}

/// A finding with more observed values and related tests than one document
/// carries; its record is several chunks long.
fn large_finding(marker: &str) -> Result<Finding, String> {
    let mut finding = gaps::test_finding()?;
    finding.related_tests = (0..60).map(related_row).collect::<Result<_, _>>()?;
    finding.related_tests_matched_total = Some(60);
    finding.activation.observed_values = (0..300)
        .map(|line| ValueFact {
            line,
            text: format!("assert_eq!(f({line}), {line}) // {marker}"),
            value: line.to_string(),
            context: ValueContext::AssertionArgument,
        })
        .collect();
    finding.evidence = (0..60)
        .map(|index| format!("per-test line {index} (case_{index})"))
        .collect();
    Ok(finding)
}

fn snapshot_of(finding: Finding) -> Result<workspace::Snapshot, String> {
    let outcome = crate::analysis_outcome::AnalysisOutcome::new(
        crate::analysis_outcome::AnalysisOutcomeKind::CompleteWithFindings,
        Default::default(),
        crate::analysis_outcome::AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 1,
            candidate_line_count: 1,
            probe_count: 1,
            finding_count: 1,
        },
        Vec::new(),
    )
    .map_err(|error| error.to_string())?;
    let output = crate::app::CheckOutput {
        value_origins: Default::default(),
        schema_version: crate::app::CHECK_OUTPUT_SCHEMA_VERSION.to_string(),
        harness_projections: Vec::new(),
        tool: "ripr".to_string(),
        mode: crate::app::Mode::Draft,
        root: std::env::temp_dir().join("gap record root"),
        base: Some("main".to_string()),
        analysis_outcome: Some(outcome),
        summary: crate::domain::Summary::default(),
        findings: vec![finding],
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: false,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        outside_root_changes: None,
        owner_opt_outs: Vec::new(),
        suppression: None,
        partial_scope: None,
        file_fact_cache: None,
        analyzed_revisions: None,
    };
    workspace::Snapshot::from_output_admitted(
        &output,
        Some("root:sha256:gap-record"),
        &super::super::repair_admission::SeamAdmission::unevaluated(),
        workspace::RefreshSource::Committed,
    )
    .map_err(|failure| failure.detail)
}

fn install(server: &McpServer, snapshot: workspace::Snapshot) {
    *server.session.blocking_lock() = workspace::WorkspaceSession {
        last_good: Some(Arc::new(snapshot)),
        ..Default::default()
    };
}

fn server() -> Result<McpServer, String> {
    McpServer::new(WorkspaceStatus::resolve_with_root(None).0, None)
        .map_err(|error| error.to_string())
}

/// One `ripr_get_gap` call under the smallest budget any legal request id
/// leaves; returns the whole wire result.
fn call(
    runtime: &tokio::runtime::Runtime,
    server: &McpServer,
    arguments: &Value,
) -> Result<Value, String> {
    let budget = super::super::outer_envelope_budget(&rmcp::model::RequestId::String(
        "q".repeat(super::super::MAX_REQUEST_ID_BYTES - 2).into(),
    ));
    let response = runtime
        .block_on(server.get_gap_tool(arguments.as_object().cloned(), budget))
        .map_err(|error| error.to_string())?;
    let rmcp::model::CallToolResponse::Complete(result) = response else {
        return Err("ripr_get_gap must complete".to_string());
    };
    let wire = serde_json::to_value(result).map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec(&wire)
        .map_err(|error| error.to_string())?
        .len();
    if bytes > budget {
        return Err(format!("result is {bytes} bytes over the {budget} budget"));
    }
    Ok(wire)
}

fn text<'a>(value: &'a Value, pointer: &str) -> Result<&'a str, String> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("no string at {pointer}: {value}"))
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())
}

#[test]
fn a_cut_record_is_read_back_whole_by_its_digest() -> Result<(), String> {
    let runtime = runtime()?;
    let server = server()?;
    install(&server, snapshot_of(large_finding("first")?)?);

    let cut = call(&runtime, &server, &json!({ "canonical_id": "gap:test:1" }))?;
    let item = &cut["structuredContent"]["item"];
    assert_eq!(item["related_tests"].as_array().map(Vec::len), Some(8));
    assert_eq!(
        item["discriminator_availability"]["observed_values_omitted"],
        288
    );
    assert_eq!(item["evidence_omitted"], 52);
    let sha256 = text(item, "/full_record/sha256")?.to_string();
    assert_eq!(text(item, "/full_record/next/tool")?, "ripr_get_gap");

    let mut arguments = item["full_record"]["next"]["arguments"].clone();
    let mut record = String::new();
    let mut calls = 0;
    loop {
        let wire = call(&runtime, &server, &arguments)?;
        let document = &wire["structuredContent"];
        assert_ne!(wire["isError"], true, "{document}");
        let chunk = &document["item"]["record_chunk"];
        assert_eq!(chunk["offset"].as_u64(), u64::try_from(record.len()).ok());
        assert_eq!(text(chunk, "/sha256")?, sha256);
        record.push_str(text(chunk, "/text")?);
        calls += 1;
        match chunk["next_cursor"].as_str() {
            Some(next) => arguments["cursor"] = json!(next),
            None => break,
        }
        assert!(calls < 64, "the continuation must end");
    }
    assert!(
        calls > 1,
        "the fixture must take several chunks, got {calls}"
    );
    assert_eq!(
        item["full_record"]["bytes"].as_u64(),
        u64::try_from(record.len()).ok()
    );
    assert_eq!(gaps::full_record::record_sha256(&record), sha256);

    // The pieces are the uncapped record, byte for byte: exactly the compact
    // serialization the projection produces with no caps.
    let session = server.session.blocking_lock();
    let snapshot = session.last_good.as_ref().ok_or("snapshot lost")?;
    let expected = snapshot
        .require_item("gap:test:1")
        .map_err(|failure| failure.detail)?
        .full_record(item.get("source_currentness"))
        .ok_or("the item must be cut")?;
    assert_eq!(record, expected);
    let full: Value = serde_json::from_str(&record).map_err(|error| error.to_string())?;
    assert_eq!(full["related_tests"].as_array().map(Vec::len), Some(60));
    assert_eq!(full["evidence"].as_array().map(Vec::len), Some(60));
    assert_eq!(full["evidence_omitted"], 0);
    assert_eq!(
        full["discriminator_availability"]["observed_values"]
            .as_array()
            .map(Vec::len),
        Some(300)
    );
    assert_eq!(
        full["discriminator_availability"]["observed_values_omitted"],
        0
    );
    // What the cut document showed is the leading part of each full list.
    for pointer in [
        "/related_tests",
        "/discriminator_availability/observed_values",
    ] {
        let shown = item.pointer(pointer).and_then(Value::as_array);
        let all = full.pointer(pointer).and_then(Value::as_array);
        assert!(
            shown
                .zip(all)
                .is_some_and(|(shown, all)| all.starts_with(shown)),
            "{pointer}"
        );
    }
    Ok(())
}

#[test]
fn a_cursor_from_another_snapshot_or_not_as_issued_is_refused() -> Result<(), String> {
    let runtime = runtime()?;
    let server = server()?;
    install(&server, snapshot_of(large_finding("first")?)?);
    let cut = call(&runtime, &server, &json!({ "canonical_id": "gap:test:1" }))?;
    let issued = text(
        &cut,
        "/structuredContent/item/full_record/next/arguments/cursor",
    )?
    .to_string();
    let parsed = gaps::full_record::RecordCursor::parse(&issued).ok_or("issued cursor")?;
    let with_offset = |offset: usize| {
        issued
            .strip_suffix(":0")
            .map(|head| format!("{head}:{offset}"))
    };

    let refusal = |cursor: &str| -> Result<(String, String), String> {
        let wire = call(
            &runtime,
            &server,
            &json!({ "canonical_id": "gap:test:1", "cursor": cursor }),
        )?;
        assert_eq!(wire["isError"], true, "{cursor}: {wire}");
        assert!(wire.pointer("/structuredContent/item").is_none(), "{wire}");
        Ok((
            text(&wire, "/structuredContent/failure/code")?.to_string(),
            text(&wire, "/structuredContent/failure/recovery")?.to_string(),
        ))
    };
    for bad in [
        String::new(),
        "record:nope".to_string(),
        format!("{issued}:1"),
        with_offset(1).ok_or("offset form")?,
        with_offset(usize::MAX).ok_or("offset form")?,
        issued.replace(&parsed.sha256, &"0".repeat(64)),
    ] {
        let (code, recovery) = refusal(&bad)?;
        assert_eq!(code, "invalid_argument", "{bad}");
        assert!(recovery.contains("without a cursor"), "{recovery}");
    }

    // A change only in what the cut document omits still moves the snapshot
    // identity, and the old cursor is not served from the new analysis.
    install(&server, snapshot_of(large_finding("second")?)?);
    let (code, recovery) = refusal(&issued)?;
    assert_eq!(code, "stale_snapshot");
    assert!(recovery.contains("item.full_record"), "{recovery}");
    Ok(())
}

#[test]
fn a_record_that_is_not_cut_is_unchanged_and_has_no_continuation() -> Result<(), String> {
    let runtime = runtime()?;
    let server = server()?;
    install(&server, snapshot_of(gaps::test_finding()?)?);
    let wire = call(&runtime, &server, &json!({ "canonical_id": "gap:test:1" }))?;
    assert!(
        wire.pointer("/structuredContent/item/full_record")
            .is_none(),
        "{wire}"
    );
    let snapshot_id = text(&wire, "/structuredContent/snapshot_id")?;
    let cursor = gaps::full_record::served_marker("record", snapshot_id, "gap:test:1");
    let refused = call(&runtime, &server, &cursor["next"]["arguments"])?;
    assert_eq!(
        refused["structuredContent"]["failure"]["code"],
        "invalid_argument"
    );
    Ok(())
}

#![cfg(not(ripr_lib_test_skip = "mcp"))]
//! #18296: after a failed `ripr_refresh` every read served from the retained
//! last-good snapshot carries the same stale marker the refresh and status
//! documents carry (#17007), and a later successful refresh clears it. A real
//! temporary Git repository drives the production refresh bridge.

use super::owner_opt_out_tests::{NO_SKIP, install, refresh, session_over, validate_tool_result};
use super::workspace::{
    AttemptFailure, CODE_ANALYSIS_FAILED, GapListFilter, GapListWindow, WorkspaceSession,
};
use crate::mcp::protocol::{
    GET_GAP_TOOL_NAME, GET_TOP_LIMITATION_TOOL_NAME, LIST_GAPS_TOOL_NAME, PREPARE_REPAIR_TOOL_NAME,
    tool_result,
};
use serde_json::{Value, json};
use std::path::Path;

const MARKER_KEYS: [&str; 4] = [
    "stale",
    "freshness_state",
    "retained_from",
    "failed_request_base",
];

/// Every snapshot-served read, by tool (or resource) name, from one session.
fn reads(
    session: &mut WorkspaceSession,
    item: &str,
    root: &Path,
) -> Result<Vec<(&'static str, Value)>, String> {
    let failed = |failure: AttemptFailure| format!("{}: {}", failure.code, failure.detail);
    let list = session
        .list_gaps(
            None,
            GapListWindow::default(),
            &GapListFilter::default(),
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .map_err(failed)?;
    let gap = session.get_gap(item, None).map_err(failed)?;
    let limitation = session.get_limitation(item, None).map_err(failed)?;
    let snapshot_id = session
        .last_good
        .as_ref()
        .map(|snapshot| snapshot.snapshot_id.clone())
        .ok_or("the session must hold a snapshot")?;
    let snapshot = session.snapshot_document(&snapshot_id).map_err(failed)?;
    // The custody route over the fixture root, without the durable store.
    let prepare = session
        .prepare_repair(item, None, None, Some(root))
        .map_err(failed)?;
    Ok(vec![
        (LIST_GAPS_TOOL_NAME, list),
        (GET_GAP_TOOL_NAME, gap),
        (GET_TOP_LIMITATION_TOOL_NAME, limitation),
        ("ripr://snapshot", snapshot),
        (PREPARE_REPAIR_TOOL_NAME, prepare),
    ])
}

#[test]
fn reads_after_a_failed_refresh_carry_the_stale_marker_until_a_good_one() -> Result<(), String> {
    let fixture = install("stale-marker", NO_SKIP, true)?;
    let snapshot = refresh(&fixture.root)?;
    let item = snapshot
        .items
        .first()
        .map(|item| item.canonical_id.clone())
        .ok_or("the fixture must produce a finding")?;
    let mut session = session_over(snapshot);
    let budget = crate::mcp::MAX_RESPONSE_BYTES;

    // Good: no read carries any marker key.
    for (surface, document) in reads(&mut session, &item, &fixture.root)? {
        if let Some(key) = MARKER_KEYS.iter().find(|key| document.get(**key).is_some()) {
            return Err(format!(
                "{surface} carries {key} before any failure: {document}"
            ));
        }
    }

    // A failed attempt retains the snapshot; every read of it is marked, at
    // the document root, with the same fields the refresh document uses.
    session.last_failure = Some(AttemptFailure::new(CODE_ANALYSIS_FAILED, "hiccup", "retry"));
    session.last_failure_base = Some("no-such-base-18296".to_string());
    for (surface, document) in reads(&mut session, &item, &fixture.root)? {
        if document.get("stale") != Some(&json!(true))
            || document.get("freshness_state") != Some(&json!("stale_after_failed_attempt"))
            || document.get("retained_from") != Some(&json!("last_good"))
            || document.get("failed_request_base") != Some(&json!("no-such-base-18296"))
        {
            return Err(format!("{surface} lost the stale marker: {document}"));
        }
        // The closed advertised schemas declare the marker.
        if surface.starts_with("ripr_") {
            validate_tool_result(surface, &tool_result(document, budget)?)?;
        }
    }

    // A good refresh (modelled as the server records it) clears the marker.
    session.last_failure = None;
    session.last_failure_base = None;
    for (surface, document) in reads(&mut session, &item, &fixture.root)? {
        if let Some(key) = MARKER_KEYS.iter().find(|key| document.get(**key).is_some()) {
            return Err(format!("{surface} kept {key} after recovery: {document}"));
        }
    }
    Ok(())
}

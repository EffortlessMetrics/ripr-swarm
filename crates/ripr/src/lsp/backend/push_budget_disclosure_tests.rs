#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;

#[test]
fn omitted_diagnostics_are_visible_without_becoming_actionable() -> Result<(), String> {
    let uri = push_test_uri()?;
    let diagnostics = (0..51)
        .map(|index| headline_diagnostic(&format!("diag:{index:02}"), true))
        .collect::<Vec<_>>();
    let selection = crate::lsp::diagnostic_budget::DiagnosticDeliverySelection::evaluate(
        &single_document_batches(diagnostics.clone())?,
        &crate::lsp::diagnostic_budget::DiagnosticBudget::default(),
        "snapshot:one",
        "evidence:one",
    );
    let omissions = selection.document_omissions();
    let omission = omissions.get(uri.as_str()).ok_or("missing omission")?;
    assert_eq!(
        (
            omission.selected_count,
            omission.omitted_count,
            omission.total_count
        ),
        (50, 1, 51)
    );
    let published = selection.diagnostics_for_document(uri.as_str(), &diagnostics);
    assert_eq!(published.len(), 51);
    assert_eq!(
        rollback_push_diagnostics(&uri, &diagnostics, Some(&selection), false),
        published,
        "rollback must restore the bounded publication, not 51 raw findings plus a summary"
    );
    assert!(
        rollback_push_diagnostics(&uri, &diagnostics, Some(&selection), true).is_empty(),
        "quarantined buffers remain withdrawn on rollback"
    );
    let limitation = published.last().ok_or("missing limitation")?;
    assert_eq!(
        limitation.code,
        Some(tower_lsp_server::ls_types::NumberOrString::String(
            "ripr-diagnostic-budget-omitted".to_string()
        ))
    );
    assert_eq!(
        limitation
            .data
            .as_ref()
            .and_then(|data| data.get("omitted_count")),
        Some(&serde_json::json!(1))
    );
    assert_eq!(
        limitation
            .data
            .as_ref()
            .and_then(|data| data.get("retrieval_route")),
        Some(&serde_json::json!("ripr/listActionableItems"))
    );
    assert!(
        limitation
            .data
            .as_ref()
            .and_then(|data| data.get("headline_eligible"))
            .is_none()
    );

    let complete = crate::lsp::diagnostic_budget::DiagnosticDeliverySelection::evaluate(
        &single_document_batches(diagnostics[..50].to_vec())?,
        &crate::lsp::diagnostic_budget::DiagnosticBudget::default(),
        "snapshot:two",
        "evidence:two",
    );
    assert!(
        complete.document_omissions().is_empty(),
        "a complete refresh retracts the limitation"
    );
    assert_eq!(
        complete
            .diagnostics_for_document(uri.as_str(), &diagnostics[..50])
            .len(),
        50
    );
    Ok(())
}

#[test]
fn byte_omission_excludes_profile_filtered() -> Result<(), String> {
    let uri = push_test_uri()?;
    let diagnostics = vec![
        headline_diagnostic("diag:eligible-a", true),
        headline_diagnostic("diag:eligible-b", true),
        headline_diagnostic("diag:filtered", false),
    ];
    let first_bytes = serde_json::to_vec(&diagnostics[0])
        .map_err(|error| error.to_string())?
        .len();
    let selection = crate::lsp::diagnostic_budget::DiagnosticDeliverySelection::evaluate(
        &single_document_batches(diagnostics)?,
        &crate::lsp::diagnostic_budget::DiagnosticBudget {
            max_serialized_bytes: first_bytes,
            ..Default::default()
        },
        "snapshot:bytes",
        "evidence:bytes",
    );
    let omissions = selection.document_omissions();
    let omission = omissions.get(uri.as_str()).ok_or("missing byte omission")?;
    assert_eq!(omission.scope, "workspace");
    assert_eq!(
        (
            omission.selected_count,
            omission.omitted_count,
            omission.total_count,
        ),
        (1, 1, 2),
        "profile-filtered evidence is not a delivery omission"
    );
    assert_eq!(omission.byte_budget, first_bytes);

    let filtered_only = crate::lsp::diagnostic_budget::DiagnosticDeliverySelection::evaluate(
        &single_document_batches(vec![headline_diagnostic("diag:filtered", false)])?,
        &crate::lsp::diagnostic_budget::DiagnosticBudget::default(),
        "snapshot:filtered",
        "evidence:filtered",
    );
    assert!(filtered_only.document_omissions().is_empty());
    Ok(())
}

#[test]
fn workspace_budget_reports_document_with_zero_selected() -> Result<(), String> {
    let first: Uri = "file:///workspace/src/a.rs"
        .parse()
        .map_err(|error| format!("parse first URI: {error}"))?;
    let second: Uri = "file:///workspace/src/b.rs"
        .parse()
        .map_err(|error| format!("parse second URI: {error}"))?;
    let by_uri = BTreeMap::from([
        (first.clone(), vec![headline_diagnostic("diag:a", true)]),
        (second.clone(), vec![headline_diagnostic("diag:b", true)]),
    ]);
    let selection = crate::lsp::diagnostic_budget::DiagnosticDeliverySelection::evaluate(
        &by_uri,
        &crate::lsp::diagnostic_budget::DiagnosticBudget {
            max_items_per_document: 1,
            max_items_per_workspace_response: 1,
            ..Default::default()
        },
        "snapshot:workspace",
        "evidence:workspace",
    );
    let omissions = selection.document_omissions();
    let omission = omissions
        .get(second.as_str())
        .ok_or("missing zero-selected omission")?;
    assert_eq!(
        (
            omission.selected_count,
            omission.omitted_count,
            omission.total_count
        ),
        (0, 1, 1)
    );
    assert_eq!(omission.scope, "workspace");
    let published = selection.diagnostics_for_document(second.as_str(), &by_uri[&second]);
    assert_eq!(
        published.len(),
        1,
        "omission is visible without a selected finding"
    );
    assert_eq!(
        rollback_push_diagnostics(&second, &by_uri[&second], Some(&selection), false),
        published,
        "rollback keeps the one visible limitation for a zero-selected document"
    );
    Ok(())
}

fn push_test_uri() -> Result<tower_lsp_server::ls_types::Uri, String> {
    "file:///workspace/src/lib.rs"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))
}

fn headline_diagnostic(id: &str, eligible: bool) -> tower_lsp_server::ls_types::Diagnostic {
    tower_lsp_server::ls_types::Diagnostic {
        message: format!("diagnostic {id}"),
        data: Some(serde_json::json!({
            "diagnostic_id": id,
            "headline_eligible": eligible,
        })),
        ..Default::default()
    }
}

fn single_document_batches(
    diagnostics: Vec<tower_lsp_server::ls_types::Diagnostic>,
) -> Result<
    std::collections::BTreeMap<
        tower_lsp_server::ls_types::Uri,
        Vec<tower_lsp_server::ls_types::Diagnostic>,
    >,
    String,
> {
    Ok(std::collections::BTreeMap::from([(
        push_test_uri()?,
        diagnostics,
    )]))
}

fn disclosure_payload(message: &str) -> Result<serde_json::Value, String> {
    let json_start = message
        .find('{')
        .ok_or_else(|| format!("disclosure is missing a JSON payload: {message}"))?;
    serde_json::from_str(&message[json_start..])
        .map_err(|err| format!("parse disclosure payload failed: {err}"))
}

#[test]
fn overflowed_push_publication_discloses_bounded_omission_summary() -> Result<(), String> {
    let diagnostics = (0..25)
        .map(|index| headline_diagnostic(&format!("diag:{index:02}"), true))
        .collect::<Vec<_>>();
    let batches = single_document_batches(diagnostics.clone())?;
    let budget = crate::lsp::diagnostic_budget::DiagnosticBudget {
        max_items_per_document: 3,
        max_items_per_workspace_response: 100,
        max_serialized_bytes: 1 << 20,
        max_inline_detail_bytes: 4096,
    };

    let selection = crate::lsp::diagnostic_budget::DiagnosticDeliverySelection::evaluate(
        &batches,
        &budget,
        "test-snapshot-profile",
        "test-complete-evidence",
    );
    let DiagnosticDeliveryOutcome::Applied {
        result,
        document_by_canonical_id,
        ..
    } = &selection.outcome
    else {
        return Err(format!(
            "expected applied budget outcome, got {:?}",
            selection.outcome
        ));
    };
    assert!(result.overflowed, "budget must report overflow");

    let disclosure = push_budget_omission_disclosure(result, &budget, document_by_canonical_id)
        .ok_or_else(|| "overflowed publication must emit an omission disclosure".to_string())?;
    assert!(
        disclosure.starts_with(
            "ripr push diagnostic delivery budget overflowed; publication is partial: "
        ),
        "disclosure must name the partial publication state: {disclosure}"
    );
    let payload = disclosure_payload(&disclosure)?;
    assert_eq!(payload["kind"], "push_delivery_budget_omission");
    assert_eq!(payload["total_canonical_items"], 25);
    assert_eq!(payload["eligible_items"], 25);
    assert_eq!(payload["selected_count"], 3);
    assert_eq!(payload["omitted_count"], 22);
    assert_eq!(
        payload["overflow_reasons"],
        serde_json::json!(["document_item_limit"])
    );
    assert_eq!(payload["budget"]["max_items_per_document"], 3);
    assert_eq!(payload["budget"]["max_items_per_workspace_response"], 100);
    assert_eq!(
        payload["omitted_by_document"]["file:///workspace/src/lib.rs"], 22,
        "per-document omitted count must cover every omitted identity: {payload}"
    );
    assert!(
        payload["complete_bytes"].as_u64().unwrap_or(0) > 0,
        "complete byte evidence must be present: {payload}"
    );
    let omitted_items = payload["omitted_items"]
        .as_array()
        .ok_or_else(|| format!("omitted_items must be an array: {payload}"))?;
    assert_eq!(
        omitted_items.len(),
        PUSH_BUDGET_DISCLOSURE_MAX_OMITTED_ITEMS,
        "omitted identities must be capped at the disclosure bound: {payload}"
    );
    assert_eq!(payload["omitted_items_total"], 22);
    assert_eq!(payload["omitted_items_truncated"], true);
    assert_eq!(omitted_items[0]["canonical_id"], "diag:03");
    assert_eq!(omitted_items[0]["reason"], "document_item_limit");

    // Selection behavior is unchanged: only budget-selected diagnostics
    // are published for the batch, plus the one in-band omission disclosure
    // the selection now owns.
    let published =
        selection.diagnostics_for_document("file:///workspace/src/lib.rs", &diagnostics);
    assert_eq!(published.len(), 4);
    let disclosure = published.last().ok_or("missing omission disclosure")?;
    assert_eq!(
        disclosure.code,
        Some(tower_lsp_server::ls_types::NumberOrString::String(
            crate::lsp::diagnostic_catalog::DIAGNOSTIC_BUDGET_OMITTED_CODE.to_string()
        ))
    );
    assert_eq!(result.selected_ids().count(), 3);
    Ok(())
}

#[test]
fn delivery_filter_reuses_budget_ids_without_reserializing() -> Result<(), String> {
    let mut batches = single_document_batches(vec![
        headline_diagnostic("diag:actionable-a", true),
        headline_diagnostic("diag:actionable-b", true),
        headline_diagnostic("diag:actionable-c", true),
    ])?;
    let budget = crate::lsp::diagnostic_budget::DiagnosticBudget {
        max_items_per_document: 2,
        ..crate::lsp::diagnostic_budget::DiagnosticBudget::default()
    };
    let selection = crate::lsp::diagnostic_budget::DiagnosticDeliverySelection::evaluate(
        &batches,
        &budget,
        "test-snapshot-profile",
        "test-complete-evidence",
    );
    let DiagnosticDeliveryOutcome::Applied {
        result,
        ids_by_document,
        ..
    } = &selection.outcome
    else {
        return Err(format!(
            "expected applied budget outcome, got {:?}",
            selection.outcome
        ));
    };
    let selected_ids = result
        .selected_ids()
        .map(str::to_string)
        .collect::<std::collections::BTreeSet<_>>();
    if selected_ids.len() != 2 {
        return Err(format!("expected two selected ids, got {selected_ids:?}"));
    }
    let document = batches
        .keys()
        .next()
        .ok_or("missing document")?
        .as_str()
        .to_string();
    let diagnostics = batches.values_mut().next().ok_or("missing batch")?.clone();
    let ordered_ids = ids_by_document.get(document.as_str()).map(Vec::as_slice);
    if ordered_ids.map(<[String]>::len) != Some(diagnostics.len()) {
        return Err(format!(
            "ids_by_document must cover the document in batch order: {ordered_ids:?}"
        ));
    }
    let served = selection.diagnostics_for_document(&document, &diagnostics);
    // Independently reserialize every diagnostic and re-derive canonical
    // identities: the stored-selection filter must agree exactly. The
    // selection appends the omission disclosure on top of the selected
    // membership, so compare the non-disclosure prefix.
    let reserialized = diagnostics
        .iter()
        .filter(|diagnostic| {
            let payload = serde_json::to_vec(diagnostic).unwrap_or_default();
            let id = crate::lsp::diagnostic_budget::diagnostic_canonical_id(
                diagnostic, &document, &payload,
            );
            selected_ids.contains(id.as_str())
        })
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(served.len(), reserialized.len() + 1);
    if served[..reserialized.len()] != reserialized[..] || reserialized.len() != 2 {
        return Err(format!(
            "stored-selection filter diverged from reserialization: served={} reserialized={}",
            served.len(),
            reserialized.len()
        ));
    }
    Ok(())
}

#[test]
fn zero_selection_serves_nothing_and_names_the_fallback() -> Result<(), String> {
    let batches = single_document_batches(vec![
        headline_diagnostic("diag:advisory-a", false),
        headline_diagnostic("diag:advisory-b", false),
    ])?;
    let selection = crate::lsp::diagnostic_budget::DiagnosticDeliverySelection::evaluate(
        &batches,
        &crate::lsp::diagnostic_budget::DiagnosticBudget::default(),
        "test-snapshot-profile",
        "test-complete-evidence",
    );
    let DiagnosticDeliveryOutcome::Applied { result, .. } = &selection.outcome else {
        return Err(format!(
            "expected applied budget outcome, got {:?}",
            selection.outcome
        ));
    };
    if !result.selected.is_empty() || result.total_canonical_items != 2 {
        return Err(format!(
            "expected collapsed selection over two items, got {result:?}"
        ));
    }
    let published = selection.diagnostics_for_document(
        "file:///workspace/src/lib.rs",
        batches.values().next().ok_or("missing batch")?,
    );
    if !published.is_empty() {
        return Err(format!(
            "a legitimately empty selection must publish nothing, got {}",
            published.len()
        ));
    }
    let message = push_budget_zero_selection_log_message(result);
    for expected in [
        "selected zero of 2 items",
        "published nothing for this round",
        "every item was omitted by the budget",
    ] {
        if !message.contains(expected) {
            return Err(format!(
                "zero-selection message missing `{expected}`: {message}"
            ));
        }
    }
    Ok(())
}

#[test]
fn non_overflowed_push_publication_emits_no_omission_disclosure() -> Result<(), String> {
    let batches = single_document_batches(vec![
        headline_diagnostic("diag:actionable", true),
        headline_diagnostic("diag:other", true),
        headline_diagnostic("diag:advisory", false),
    ])?;
    let selection = crate::lsp::diagnostic_budget::DiagnosticDeliverySelection::evaluate(
        &batches,
        &crate::lsp::diagnostic_budget::DiagnosticBudget::default(),
        "test-snapshot-profile",
        "test-complete-evidence",
    );
    let DiagnosticDeliveryOutcome::Applied {
        result,
        document_by_canonical_id,
        ..
    } = &selection.outcome
    else {
        return Err(format!(
            "expected applied budget outcome, got {:?}",
            selection.outcome
        ));
    };
    assert!(
        !result.overflowed,
        "profile filtering alone must not count as overflow"
    );
    assert_eq!(
        result.omitted.len(),
        1,
        "the profile-filtered diagnostic is still recorded as omitted"
    );
    assert!(
        push_budget_omission_disclosure(
            result,
            &crate::lsp::diagnostic_budget::DiagnosticBudget::default(),
            document_by_canonical_id,
        )
        .is_none(),
        "non-overflowed publication must stay silent"
    );
    Ok(())
}

#[test]
fn budget_error_fallback_serves_bounded_subset_and_names_the_partial_state() -> Result<(), String> {
    let diagnostics = vec![
        headline_diagnostic("diag:first", true),
        headline_diagnostic("diag:second", true),
    ];
    let batches = single_document_batches(diagnostics.clone())?;
    let invalid_budget = crate::lsp::diagnostic_budget::DiagnosticBudget {
        max_items_per_document: 0,
        ..crate::lsp::diagnostic_budget::DiagnosticBudget::default()
    };

    let selection = crate::lsp::diagnostic_budget::DiagnosticDeliverySelection::evaluate(
        &batches,
        &invalid_budget,
        "test-snapshot-profile",
        "test-complete-evidence",
    );
    let DiagnosticDeliveryOutcome::Unavailable { detail, .. } = &selection.outcome else {
        return Err(format!(
            "expected unavailable budget outcome, got {:?}",
            selection.outcome
        ));
    };
    assert!(
        detail.contains("max_items_per_document"),
        "fallback detail must name the failing limit: {detail}"
    );

    // An unavailable budget never serves unfiltered: it serves at most the
    // per-document item cap (here zero, so no regular diagnostics) plus one
    // in-band unavailable diagnostic disclosing the partial state.
    let published =
        selection.diagnostics_for_document("file:///workspace/src/lib.rs", &diagnostics);
    assert_eq!(
        published.len(),
        1,
        "fallback must serve only the in-band unavailable diagnostic, got {}",
        published.len()
    );
    assert_eq!(
        published[0].code,
        Some(tower_lsp_server::ls_types::NumberOrString::String(
            "ripr-diagnostic-budget-omitted".to_string()
        )),
        "the served item must be the governed budget-omitted disclosure"
    );
    let data = published[0]
        .data
        .as_ref()
        .ok_or("disclosure must carry data")?;
    assert_eq!(
        data.get("delivery_unavailable"),
        Some(&serde_json::json!(true)),
        "disclosure must be typed as a delivery limitation, got {data}"
    );
    assert_eq!(
        data.get("reason"),
        Some(&serde_json::json!("evaluation_failure")),
        "disclosure must name the failure family, got {data}"
    );

    let message = push_budget_unavailable_log_message(detail);
    assert!(
        message.contains("push diagnostic delivery budget unavailable"),
        "fallback disclosure must name the unavailable budget: {message}"
    );
    assert!(
        message.contains("bounded subset"),
        "fallback disclosure must state delivery was a bounded subset: {message}"
    );
    assert!(
        message.contains("budget enforcement was not applied"),
        "fallback disclosure must name the partial state explicitly: {message}"
    );
    Ok(())
}

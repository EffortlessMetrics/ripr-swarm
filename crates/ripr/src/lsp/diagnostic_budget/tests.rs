#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;

fn item(
    id: &str,
    document: &str,
    key: DiagnosticSelectionKey,
    payload_bytes: usize,
) -> DiagnosticBudgetItem {
    DiagnosticBudgetItem {
        canonical_id: id.to_string(),
        document: document.to_string(),
        payload_bytes,
        inline_detail_bytes: 0,
        eligibility: DiagnosticBudgetEligibility::Actionable,
        selection_key: key,
    }
}

fn key(route: u8, causal: u8, evidence: u8) -> DiagnosticSelectionKey {
    DiagnosticSelectionKey {
        repair_route_rank: route,
        causal_rank: causal,
        evidence_rank: u32::from(evidence),
    }
}

#[test]
fn diagnostic_bridge_preserves_identity_and_actionability() -> Result<(), String> {
    let uri = "file:///workspace/src/lib.rs"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))?;
    let first = tower_lsp_server::ls_types::Diagnostic {
        data: Some(serde_json::json!({
            "diagnostic_id": "finding:first",
            "source": "gap_decision_ledger",
            "canonical_gap_id": "gap:first",
            "gap_state": "baseline_only",
            "repairability": "no_action",
        })),
        ..Default::default()
    };
    let second = tower_lsp_server::ls_types::Diagnostic {
        data: Some(serde_json::json!({
            "diagnostic_id": "finding:second",
            "source": "gap_decision_ledger",
            "canonical_gap_id": "gap:second",
            "gap_state": "actionable",
            "repairability": "repairable",
        })),
        ..Default::default()
    };
    let diagnostics = std::collections::BTreeMap::from([(uri, vec![first, second])]);

    let items = build_budget_items_from_diagnostics(&diagnostics)
        .map_err(|err| format!("build budget items: {err}"))?;
    if items.len() != 2 {
        return Err(format!("expected two budget items, got {items:?}"));
    }
    if items[0].canonical_id != "finding:first" || items[1].canonical_id != "finding:second" {
        return Err(format!("producer identities were not preserved: {items:?}"));
    }
    if items[0].eligibility != DiagnosticBudgetEligibility::ProfileFiltered {
        return Err("non-actionable canonical gap consumed the budget".to_string());
    }
    if items[1].eligibility != DiagnosticBudgetEligibility::Actionable {
        return Err("actionable canonical gap was profile-filtered".to_string());
    }
    Ok(())
}

fn seam_diagnostic_at_generation(
    seam_id: &str,
    generation: Option<u64>,
) -> tower_lsp_server::ls_types::Diagnostic {
    let mut data = serde_json::json!({
        "diagnostic_id": format!("seam:{seam_id}"),
        "seam_id": seam_id,
        "grip_class": "ungripped",
        "headline_eligible": true,
    });
    if let (Some(generation), Some(object)) = (generation, data.as_object_mut()) {
        object.insert(
            "evidence_identity".to_string(),
            serde_json::json!({ "snapshot_id": format!("snapshot:{generation}") }),
        );
    }
    tower_lsp_server::ls_types::Diagnostic {
        message: "No test path detected for this".to_string(),
        data: Some(data),
        ..Default::default()
    }
}

/// The seam diagnostics of one document as a refresh at `generation`
/// stamps them, selected under a byte limit that fits exactly `fits`
/// of them when the session identity is not counted.
fn selected_seams_at_generation(
    generation: u64,
    fits: usize,
) -> Result<(Vec<String>, usize), String> {
    let uri = "file:///workspace/src/lib.rs"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))?;
    let seams = ["a1", "b2", "c3", "d4"];
    let unstamped = serde_json::to_vec(&seam_diagnostic_at_generation("a1", None))
        .map_err(|err| format!("serialize unstamped diagnostic: {err}"))?
        .len();
    let diagnostics = std::collections::BTreeMap::from([(
        uri,
        seams
            .iter()
            .map(|seam| seam_diagnostic_at_generation(seam, Some(generation)))
            .collect::<Vec<_>>(),
    )]);
    let budget = DiagnosticBudget {
        max_serialized_bytes: unstamped * fits,
        ..DiagnosticBudget::default()
    };
    let selection = DiagnosticDeliverySelection::evaluate(
        &diagnostics,
        &budget,
        "profile",
        "complete-evidence",
    );
    match &selection.outcome {
        DiagnosticDeliveryOutcome::Applied { result, .. } => Ok((
            result.selected_ids().map(str::to_string).collect(),
            result.complete_bytes,
        )),
        DiagnosticDeliveryOutcome::Unavailable { detail, .. } => {
            Err(format!("budget selection unavailable: {detail}"))
        }
    }
}

fn diff_finding_diagnostic(finding_id: &str) -> tower_lsp_server::ls_types::Diagnostic {
    tower_lsp_server::ls_types::Diagnostic {
        message: "Tests only loosely check this".to_string(),
        data: Some(serde_json::json!({
            "diagnostic_id": finding_id,
            "finding_id": finding_id,
            "probe_id": finding_id,
            "delivery_eligible": true,
        })),
        ..Default::default()
    }
}

#[test]
fn change_caused_finding_is_selected_before_seam_inventory_rows() -> Result<(), String> {
    let uri = "file:///workspace/src/lib.rs"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))?;
    // Seam ids are hex and sort before `probe:`; the finding is last in
    // both document order and canonical-id order.
    let finding_id = "probe:src_lib.rs:static_unknown:bb102fd7";
    let diagnostics = std::collections::BTreeMap::from([(
        uri,
        vec![
            seam_diagnostic_at_generation("00b48d58", Some(2)),
            seam_diagnostic_at_generation("01812133", Some(2)),
            seam_diagnostic_at_generation("0188c9a0", Some(2)),
            diff_finding_diagnostic(finding_id),
        ],
    )]);
    let items = build_budget_items_from_diagnostics(&diagnostics)
        .map_err(|err| format!("build budget items: {err}"))?;
    if items.len() != 4
        || items
            .iter()
            .any(|item| item.eligibility != DiagnosticBudgetEligibility::Actionable)
    {
        return Err(format!(
            "fixture: four actionable items expected, got {items:?}"
        ));
    }
    let finding_bytes = items
        .iter()
        .find(|item| item.canonical_id == finding_id)
        .map(|item| item.payload_bytes)
        .ok_or_else(|| format!("fixture: finding item missing from {items:?}"))?;
    let seam_bytes = items
        .iter()
        .filter(|item| item.canonical_id != finding_id)
        .map(|item| item.payload_bytes)
        .max()
        .unwrap_or(0);
    // Room for the finding and one seam row, not for all four.
    let budget = DiagnosticBudget {
        max_serialized_bytes: finding_bytes + seam_bytes,
        ..DiagnosticBudget::default()
    };
    let result = evaluate_diagnostic_budget(items, &budget, "profile", "complete-evidence")
        .map_err(|err| format!("evaluate budget: {err}"))?;
    let selected = result.selected_ids().collect::<Vec<_>>();
    if selected.first().copied() != Some(finding_id) {
        return Err(format!(
            "the finding on the changed line must be selected first, selected {selected:?}"
        ));
    }
    let omitted = result.omitted_ids().collect::<Vec<_>>();
    if omitted.len() != 2 || omitted.contains(&finding_id) {
        return Err(format!(
            "the limit must omit two seam rows and never the finding, omitted {omitted:?}"
        ));
    }
    Ok(())
}

/// A list the byte limit cuts keeps the findings `ripr check` puts first. The
/// canonical ids sort the other way round, and decided before.
#[test]
fn a_cut_list_keeps_the_findings_check_puts_first() -> Result<(), String> {
    use crate::domain::{ExposureClass, SourceCurrentness};
    let finding = |id: &str, class| -> Result<crate::domain::Finding, String> {
        let mut finding = crate::mcp::gaps::test_finding()?;
        finding.id = id.to_string();
        finding.class = class;
        Ok(finding)
    };
    let mut removed = finding("probe:a", ExposureClass::ReachableUnrevealed)?;
    removed.source_currentness = SourceCurrentness::BaseDeleted;
    let findings = [
        removed,
        finding("probe:b", ExposureClass::StaticUnknown)?,
        finding("probe:c", ExposureClass::WeaklyExposed)?,
        finding("probe:d", ExposureClass::ReachableUnrevealed)?,
    ];
    let uri = "file:///workspace/src/lib.rs"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))?;
    // `probe:d` is only a member of the group that `probe:e` represents.
    let mut group = diff_finding_diagnostic("probe:e");
    if let Some(data) = group.data.as_mut() {
        data["raw_findings"] = serde_json::json!([{ "finding_id": "probe:d" }]);
    }
    let diagnostics = std::collections::BTreeMap::from([(
        uri,
        vec![
            diff_finding_diagnostic("probe:a"),
            diff_finding_diagnostic("probe:b"),
            diff_finding_diagnostic("probe:c"),
            diff_finding_diagnostic("probe:unranked"),
            group,
        ],
    )]);
    let selection =
        DiagnosticDeliverySelection::evaluate_for_findings(&diagnostics, &findings, "p", "e");
    let DiagnosticDeliveryOutcome::Applied { result, .. } = &selection.outcome else {
        return Err("expected an applied selection".to_string());
    };
    assert_eq!(
        result.selected_ids().collect::<Vec<_>>(),
        ["probe:e", "probe:c", "probe:b", "probe:a", "probe:unranked"]
    );
    Ok(())
}

/// The findings of the change get room of their own, up to a limit; the
/// inventory rows of the repository keep the 64 KiB they had.
#[test]
fn findings_of_the_change_enlarge_the_byte_limit() -> Result<(), String> {
    let uri = |index: usize| {
        format!("file:///workspace/src/m{index}.rs")
            .parse::<tower_lsp_server::ls_types::Uri>()
            .map_err(|err| format!("parse test URI: {err}"))
    };
    let selected = |ids: &str, count: usize| -> Result<(usize, usize), String> {
        let mut diagnostics = std::collections::BTreeMap::new();
        for index in 0..count {
            let mut row = diff_finding_diagnostic(&format!("probe:{index:04}"));
            if ids == "seam"
                && let Some(data) = row.data.as_mut()
            {
                data["seam_id"] = serde_json::json!(format!("{index:04}"));
                data["grip_class"] = serde_json::json!("weakly_gripped");
            }
            row.message = "x".repeat(2_000);
            diagnostics.insert(uri(index)?, vec![row]);
        }
        let selection =
            DiagnosticDeliverySelection::evaluate_for_findings(&diagnostics, &[], "p", "e");
        let DiagnosticDeliveryOutcome::Applied { result, .. } = &selection.outcome else {
            return Err("expected an applied selection".to_string());
        };
        assert_eq!(
            result.eligible_items, count,
            "{ids}: fixture must be eligible"
        );
        assert!(result.selected_bytes <= selection.budget.max_serialized_bytes);
        Ok((result.selected.len(), selection.budget.max_serialized_bytes))
    };
    assert_eq!(selected("finding", 200)?.0, 200);
    let (many, limit) = selected("finding", 400)?;
    assert!(many < 400, "{many}");
    assert_eq!(
        limit,
        DEFAULT_MAX_SERIALIZED_BYTES + MAX_CHANGE_CAUSED_EXTRA_BYTES
    );
    let (rows, limit) = selected("seam", 200)?;
    assert!(rows < 40, "{rows}");
    assert_eq!(limit, DEFAULT_MAX_SERIALIZED_BYTES);
    Ok(())
}

#[test]
fn only_a_diff_finding_gets_the_change_caused_rank() -> Result<(), String> {
    let rank = |data: serde_json::Value| {
        diagnostic_causal_rank(&tower_lsp_server::ls_types::Diagnostic {
            data: Some(data),
            ..Default::default()
        })
    };
    let cases = [
        (
            serde_json::json!({"finding_id": "probe:a"}),
            CHANGE_CAUSED_CAUSAL_RANK,
        ),
        (
            serde_json::json!({"seam_id": "00b4"}),
            INVENTORY_CAUSAL_RANK,
        ),
        (
            serde_json::json!({"finding_id": "probe:a", "seam_id": "00b4"}),
            INVENTORY_CAUSAL_RANK,
        ),
        (
            serde_json::json!({"finding_id": "probe:a", "source": "gap_decision_ledger"}),
            INVENTORY_CAUSAL_RANK,
        ),
        (serde_json::json!({"finding_id": 7}), INVENTORY_CAUSAL_RANK),
        (serde_json::json!({}), INVENTORY_CAUSAL_RANK),
    ];
    for (data, expected) in cases {
        let actual = rank(data.clone());
        if actual != expected {
            return Err(format!("{data}: causal rank {actual}, expected {expected}"));
        }
    }
    let without_data = diagnostic_causal_rank(&tower_lsp_server::ls_types::Diagnostic::default());
    if without_data != INVENTORY_CAUSAL_RANK {
        return Err(format!("a diagnostic without data ranked {without_data}"));
    }
    Ok(())
}

#[test]
fn byte_budget_measures_a_seam_diagnostic_without_its_session_identity() -> Result<(), String> {
    let uri = "file:///workspace/src/lib.rs"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))?;
    let measure = |diagnostic: tower_lsp_server::ls_types::Diagnostic| {
        build_budget_items_from_diagnostics(&std::collections::BTreeMap::from([(
            uri.clone(),
            vec![diagnostic],
        )]))
        .map_err(|err| format!("build budget items: {err}"))
        .and_then(|items| match items.as_slice() {
            [item] => Ok(item.payload_bytes),
            other => Err(format!("expected one budget item, got {other:?}")),
        })
    };
    // Independent oracle: the same diagnostic serialized with the member
    // never inserted, not the production subtraction.
    let unstamped = serde_json::to_vec(&seam_diagnostic_at_generation("a1", None))
        .map_err(|err| format!("serialize unstamped diagnostic: {err}"))?
        .len();
    for generation in [1, 9, 10, 99, 100, 123_456] {
        let stamped = seam_diagnostic_at_generation("a1", Some(generation));
        let serialized = serde_json::to_vec(&stamped)
            .map_err(|err| format!("serialize stamped diagnostic: {err}"))?
            .len();
        if serialized <= unstamped {
            return Err(format!(
                "fixture: generation {generation} must add identity bytes ({serialized} <= {unstamped})"
            ));
        }
        let measured = measure(stamped)?;
        if measured != unstamped {
            return Err(format!(
                "generation {generation}: measured {measured} bytes, expected the unstamped {unstamped}"
            ));
        }
    }
    // Control: evidence bytes still count. A longer seam id is evidence.
    let longer = measure(seam_diagnostic_at_generation("a1-longer", Some(9)))?;
    if longer <= unstamped {
        return Err(format!(
            "a longer seam id must cost more bytes, got {longer} against {unstamped}"
        ));
    }
    Ok(())
}

#[test]
fn byte_budget_selection_does_not_depend_on_session_age() -> Result<(), String> {
    // `snapshot:9` and `snapshot:10` differ by one byte per diagnostic.
    // Counting it dropped one more diagnostic from a session ten
    // refreshes old than from a fresh session on the same workspace.
    let (fresh, fresh_bytes) = selected_seams_at_generation(9, 3)?;
    if fresh.len() != 3 {
        return Err(format!(
            "fixture: the limit must fit three of four seams, selected {fresh:?}"
        ));
    }
    for generation in [10, 100, 1_000_000] {
        let (aged, aged_bytes) = selected_seams_at_generation(generation, 3)?;
        if aged != fresh {
            return Err(format!(
                "generation {generation} selected {aged:?}, a fresh session selected {fresh:?}"
            ));
        }
        if aged_bytes != fresh_bytes {
            return Err(format!(
                "generation {generation} reported {aged_bytes} complete bytes, fresh reported {fresh_bytes}"
            ));
        }
    }
    // Control: the limit is live. One diagnostic fewer fits a smaller one.
    let (tighter, _) = selected_seams_at_generation(9, 2)?;
    if tighter.len() != 2 {
        return Err(format!(
            "a two-diagnostic limit must select two seams, selected {tighter:?}"
        ));
    }
    Ok(())
}

#[test]
fn diagnostic_bridge_uses_explicit_seam_and_preview_eligibility() -> Result<(), String> {
    let uri = "file:///workspace/src/lib.rs"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))?;
    let seam = tower_lsp_server::ls_types::Diagnostic {
        data: Some(serde_json::json!({
            "diagnostic_id": "seam:headline",
            "seam_id": "seam:headline",
            "headline_eligible": true,
        })),
        ..Default::default()
    };
    let preview = tower_lsp_server::ls_types::Diagnostic {
        data: Some(serde_json::json!({
            "diagnostic_id": "finding:preview",
            "finding_id": "finding:preview",
            "canonical_gap_id": "gap:preview",
            "preview_actionability": {"repair_packet_ready": true},
        })),
        ..Default::default()
    };
    let diagnostics = std::collections::BTreeMap::from([(uri, vec![seam, preview])]);

    let items = build_budget_items_from_diagnostics(&diagnostics)
        .map_err(|err| format!("build budget items: {err}"))?;
    if !items
        .iter()
        .all(|item| item.eligibility == DiagnosticBudgetEligibility::Actionable)
    {
        return Err(format!(
            "explicit producer eligibility was not preserved: {items:?}"
        ));
    }
    Ok(())
}

#[test]
fn legacy_fallback_identity_is_stable_when_diagnostics_are_reordered() -> Result<(), String> {
    let uri = "file:///workspace/src/lib.rs"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))?;
    let first = tower_lsp_server::ls_types::Diagnostic {
        message: "first legacy diagnostic".to_string(),
        ..Default::default()
    };
    let second = tower_lsp_server::ls_types::Diagnostic {
        message: "second legacy diagnostic".to_string(),
        ..Default::default()
    };
    let forward =
        std::collections::BTreeMap::from([(uri.clone(), vec![first.clone(), second.clone()])]);
    let reversed = std::collections::BTreeMap::from([(uri, vec![second, first])]);
    let forward_ids = build_budget_items_from_diagnostics(&forward)
        .map_err(|err| format!("build forward budget items: {err}"))?
        .into_iter()
        .map(|item| item.canonical_id)
        .collect::<std::collections::BTreeSet<_>>();
    let reversed_ids = build_budget_items_from_diagnostics(&reversed)
        .map_err(|err| format!("build reversed budget items: {err}"))?
        .into_iter()
        .map(|item| item.canonical_id)
        .collect::<std::collections::BTreeSet<_>>();
    if forward_ids != reversed_ids {
        return Err(format!(
            "legacy fallback identities changed after reordering: forward={forward_ids:?}, reversed={reversed_ids:?}"
        ));
    }
    Ok(())
}

#[test]
fn diagnostic_bridge_fails_closed_for_missing_or_negative_eligibility() -> Result<(), String> {
    let uri = "file:///workspace/src/lib.rs"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))?;
    let no_metadata = tower_lsp_server::ls_types::Diagnostic::default();
    let non_headline_seam = tower_lsp_server::ls_types::Diagnostic {
        data: Some(serde_json::json!({
            "diagnostic_id": "seam:advisory",
            "headline_eligible": false,
        })),
        ..Default::default()
    };
    let incomplete_preview = tower_lsp_server::ls_types::Diagnostic {
        data: Some(serde_json::json!({
            "diagnostic_id": "finding:incomplete-preview",
            "preview_actionability": {"repair_packet_ready": false},
        })),
        ..Default::default()
    };
    let diagnostics = std::collections::BTreeMap::from([(
        uri,
        vec![no_metadata, non_headline_seam, incomplete_preview],
    )]);

    let items = build_budget_items_from_diagnostics(&diagnostics)
        .map_err(|err| format!("build budget items: {err}"))?;
    if items.len() != 3
        || items
            .iter()
            .any(|item| item.eligibility != DiagnosticBudgetEligibility::ProfileFiltered)
    {
        return Err(format!(
            "missing or negative producer eligibility was over-credited: {items:?}"
        ));
    }
    if !items[0]
        .canonical_id
        .starts_with("location:file:///workspace/src/lib.rs:")
    {
        return Err(format!(
            "legacy diagnostic identity was not deterministic: {items:?}"
        ));
    }
    Ok(())
}

#[test]
fn diagnostic_bridge_reads_ordinary_eligibility_after_family_authority() -> Result<(), String> {
    let uri = "file:///workspace/src/lib.rs"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))?;
    let ordinary = tower_lsp_server::ls_types::Diagnostic {
        data: Some(serde_json::json!({
            "diagnostic_id": "finding:ordinary",
            "delivery_eligible": true,
        })),
        ..Default::default()
    };
    let family_override = tower_lsp_server::ls_types::Diagnostic {
        data: Some(serde_json::json!({
            "diagnostic_id": "finding:family-override",
            "headline_eligible": false,
            "delivery_eligible": true,
        })),
        ..Default::default()
    };
    let diagnostics = std::collections::BTreeMap::from([(uri, vec![ordinary, family_override])]);

    let items = build_budget_items_from_diagnostics(&diagnostics)
        .map_err(|err| format!("build budget items: {err}"))?;
    if items[0].eligibility != DiagnosticBudgetEligibility::Actionable
        || items[1].eligibility != DiagnosticBudgetEligibility::ProfileFiltered
    {
        return Err(format!(
            "ordinary eligibility or family precedence regressed: {items:?}"
        ));
    }
    Ok(())
}

/// #6847 discriminating test (red before the fix): a production preview
/// diagnostic carries the shared validator's fail-closed packet verdict
/// (`repair_packet_ready: false`) next to the producer's unconditional
/// `delivery_eligible: true` stamp (applied after profile admission).
/// The packet verdict gates the repair-packet surface, not delivery, so
/// the item must be selected — never omitted as `profile_filtered` — and
/// its listed id must be the producer probe id that
/// `ripr.collectContext` resolves (#6848), not the projection-local
/// `finding:<hash>`. The unstamped control stays fail-closed: a
/// withheld item is exactly one the producer did not admit.
#[test]
fn producer_stamp_delivers_packet_not_ready_preview_finding() -> Result<(), String> {
    let uri = "file:///workspace/src/pricing.ts"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))?;
    let preview = tower_lsp_server::ls_types::Diagnostic {
        data: Some(serde_json::json!({
            "schema_version": "0.1",
            "diagnostic_id": "finding:7a904c15d4d16974",
            "finding_id": "probe:src_pricing.ts:typescript_preview:bd772dc8",
            "delivery_eligible": true,
            "preview_actionability": {"repair_packet_ready": false},
        })),
        ..Default::default()
    };
    let unstamped_control = tower_lsp_server::ls_types::Diagnostic {
        data: Some(serde_json::json!({
            "diagnostic_id": "finding:7a904c15d4d16974",
            "finding_id": "probe:src_pricing.ts:typescript_preview:bd772dc8",
            "preview_actionability": {"repair_packet_ready": false},
        })),
        ..Default::default()
    };

    let stamped = std::collections::BTreeMap::from([(uri.clone(), vec![preview.clone()])]);
    let items = build_budget_items_from_diagnostics(&stamped)
        .map_err(|err| format!("build budget items: {err}"))?;
    if items.len() != 1 || items[0].eligibility != DiagnosticBudgetEligibility::Actionable {
        return Err(format!(
            "a producer-stamped preview finding must stay deliverable regardless of \
                 packet readiness, got {items:?}"
        ));
    }
    if items[0].canonical_id != "probe:src_pricing.ts:typescript_preview:bd772dc8" {
        return Err(format!(
            "the listed id must be the producer probe id collectContext resolves, got {}",
            items[0].canonical_id
        ));
    }
    let selection = DiagnosticDeliverySelection::evaluate(
        &stamped,
        &DiagnosticBudget::default(),
        "snapshot:s1:profile:full",
        "evidence:e1",
    );
    let DiagnosticDeliveryOutcome::Applied { result, .. } = &selection.outcome else {
        return Err("expected an applied delivery selection".to_string());
    };
    if result.selected.len() != 1 || !result.omitted.is_empty() {
        return Err(format!(
            "the stamped preview finding must be selected with nothing omitted: \
                 selected={:?}, omitted={:?}",
            result.selected, result.omitted
        ));
    }
    if selection
        .diagnostics_for_document(uri.as_str(), &stamped[&uri])
        .len()
        != 1
    {
        return Err("the selection must deliver the stamped preview finding".to_string());
    }

    let control = std::collections::BTreeMap::from([(uri, vec![unstamped_control])]);
    let control_items = build_budget_items_from_diagnostics(&control)
        .map_err(|err| format!("build control budget items: {err}"))?;
    if control_items[0].eligibility != DiagnosticBudgetEligibility::ProfileFiltered {
        return Err(format!(
            "the same payload without the producer stamp must stay fail-closed: {:?}",
            control_items
        ));
    }
    Ok(())
}

#[test]
fn scope_guard_disclosure_delivers_only_through_the_producer_signal() -> Result<(), String> {
    // #4325: the scope-guard warning reaches editors only through the
    // producer-owned `delivery_eligible` stamp. The governed catalog code
    // is an identity, not an eligibility authority: the same warning
    // without the stamp — and any lookalike code — must stay
    // profile-filtered and serve an empty delivered surface.
    let uri = "file:///workspace"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))?;
    let scope_code = crate::lsp::diagnostic_catalog::DIFF_SCOPE_OVERSIZED_CODE;
    let with_code = |code: &str, stamped: bool| tower_lsp_server::ls_types::Diagnostic {
        range: tower_lsp_server::ls_types::Range::default(),
        severity: Some(tower_lsp_server::ls_types::DiagnosticSeverity::WARNING),
        code: Some(tower_lsp_server::ls_types::NumberOrString::String(
            code.to_string(),
        )),
        source: Some("ripr".to_string()),
        message: "diff_scope_oversized: bounded guard message".to_string(),
        data: stamped.then_some(serde_json::json!({ "delivery_eligible": true })),
        ..Default::default()
    };
    let delivered_for = |diagnostic: tower_lsp_server::ls_types::Diagnostic| {
        let diagnostics = std::collections::BTreeMap::from([(uri.clone(), vec![diagnostic])]);
        let selection = DiagnosticDeliverySelection::evaluate(
            &diagnostics,
            &DiagnosticBudget::default(),
            "snapshot:s1:profile:actionable",
            "evidence:e1",
        );
        let served = selection.diagnostics_for_document(uri.as_str(), &diagnostics[&uri]);
        (selection, served)
    };

    let (stamped_selection, stamped_served) = delivered_for(with_code(scope_code, true));
    if stamped_served.len() != 1 {
        return Err(format!(
            "the producer-stamped scope-guard disclosure must deliver: {stamped_served:?}"
        ));
    }
    let DiagnosticDeliveryOutcome::Applied { result, .. } = &stamped_selection.outcome else {
        return Err("expected an applied delivery selection".to_string());
    };
    if result.selected.len() != 1 || !result.omitted.is_empty() {
        return Err(format!(
            "the stamped disclosure must be the one selected item: selected={:?}, omitted={:?}",
            result.selected, result.omitted
        ));
    }

    for (code, label) in [
        (scope_code, "the governed code without the producer stamp"),
        ("ripr-scope-diff-oversized-lookalike", "a lookalike code"),
    ] {
        let (selection, served) = delivered_for(with_code(code, false));
        if !served.is_empty() {
            return Err(format!("{label} must not deliver: {served:?}"));
        }
        let DiagnosticDeliveryOutcome::Applied { result, .. } = &selection.outcome else {
            return Err("expected an applied delivery selection".to_string());
        };
        if result.eligible_items != 0 {
            return Err(format!("{label} must not count as eligible: {result:?}"));
        }
        if result.selected.len() != 1
            && result
                .omitted
                .iter()
                .any(|item| item.reason != OmittedDiagnosticReason::ProfileFiltered)
        {
            return Err(format!(
                "{label} must be omitted as profile-filtered, not budget-overflowed: {:?}",
                result.omitted
            ));
        }
    }
    Ok(())
}

#[test]
fn selection_is_deterministic_and_uses_evidence_owned_order() -> Result<(), String> {
    let budget = DiagnosticBudget {
        max_items_per_document: 2,
        max_items_per_workspace_response: 2,
        max_serialized_bytes: 100,
        max_inline_detail_bytes: 10,
    };
    let first = evaluate_diagnostic_budget(
        [
            item("gap:b", "src/b.rs", key(1, 0, 0), 10),
            item("gap:a", "src/a.rs", key(0, 1, 0), 10),
            item("gap:c", "src/c.rs", key(0, 1, 0), 10),
        ],
        &budget,
        "snapshot:s1:profile:actionable",
        "evidence:e1",
    )
    .map_err(|error| error.to_string())?;
    let second = evaluate_diagnostic_budget(
        [
            item("gap:c", "src/c.rs", key(0, 1, 0), 10),
            item("gap:a", "src/a.rs", key(0, 1, 0), 10),
            item("gap:b", "src/b.rs", key(1, 0, 0), 10),
        ],
        &budget,
        "snapshot:s1:profile:actionable",
        "evidence:e1",
    )
    .map_err(|error| error.to_string())?;
    assert_eq!(first, second);
    assert_eq!(
        first.selected_ids().collect::<Vec<_>>(),
        vec!["gap:a", "gap:c"]
    );
    assert_eq!(first.omitted_ids().collect::<Vec<_>>(), vec!["gap:b"]);
    assert!(first.overflowed);
    assert!(
        first
            .overflow_reasons
            .contains(&DiagnosticOverflowReason::WorkspaceItemLimit)
    );
    Ok(())
}

#[test]
fn document_and_byte_limits_record_each_omission() -> Result<(), String> {
    let budget = DiagnosticBudget {
        max_items_per_document: 1,
        max_items_per_workspace_response: 10,
        max_serialized_bytes: 15,
        max_inline_detail_bytes: 10,
    };
    let result = evaluate_diagnostic_budget(
        [
            item("gap:a", "src/a.rs", key(0, 0, 0), 10),
            item("gap:b", "src/a.rs", key(0, 0, 1), 10),
            item("gap:c", "src/b.rs", key(0, 0, 2), 10),
        ],
        &budget,
        "snapshot:s1:profile:actionable",
        "evidence:e1",
    )
    .map_err(|error| error.to_string())?;
    assert_eq!(result.selected_ids().collect::<Vec<_>>(), vec!["gap:a"]);
    assert_eq!(
        result.omitted,
        vec![
            OmittedDiagnosticItem {
                canonical_id: "gap:b".to_string(),
                reason: OmittedDiagnosticReason::DocumentItemLimit,
            },
            OmittedDiagnosticItem {
                canonical_id: "gap:c".to_string(),
                reason: OmittedDiagnosticReason::SerializedByteLimit,
            },
        ]
    );
    assert!(
        result
            .overflow_reasons
            .contains(&DiagnosticOverflowReason::DocumentItemLimit)
    );
    assert!(
        result
            .overflow_reasons
            .contains(&DiagnosticOverflowReason::SerializedByteLimit)
    );
    Ok(())
}

#[test]
fn first_item_over_byte_budget_is_omitted_not_selected() -> Result<(), String> {
    let result = evaluate_diagnostic_budget(
        [item("gap:oversized", "src/a.rs", key(0, 0, 0), 10)],
        &DiagnosticBudget {
            max_serialized_bytes: 5,
            ..DiagnosticBudget::default()
        },
        "snapshot:s1:profile:actionable",
        "evidence:e1",
    )
    .map_err(|error| error.to_string())?;
    // The byte limit is a transport bound: a lone oversized diagnostic is
    // omitted and disclosed, never selected just because it is first.
    assert!(result.selected_ids().next().is_none());
    assert_eq!(
        result.omitted,
        [OmittedDiagnosticItem {
            canonical_id: "gap:oversized".to_string(),
            reason: OmittedDiagnosticReason::SerializedByteLimit,
        }]
    );
    assert!(result.overflowed);
    assert!(
        result
            .overflow_reasons
            .contains(&DiagnosticOverflowReason::SerializedByteLimit)
    );
    Ok(())
}

#[test]
fn oversized_inline_detail_stays_selected_with_explicit_omission() -> Result<(), String> {
    let mut candidate = item("gap:a", "src/a.rs", key(0, 0, 0), 10);
    candidate.inline_detail_bytes = 100;
    let result = evaluate_diagnostic_budget(
        [candidate],
        &DiagnosticBudget {
            max_inline_detail_bytes: 10,
            ..DiagnosticBudget::default()
        },
        "snapshot:s1:profile:actionable",
        "evidence:e1",
    )
    .map_err(|error| error.to_string())?;
    assert_eq!(result.selected.len(), 1);
    assert!(result.selected[0].inline_detail_omitted);
    assert!(
        result
            .overflow_reasons
            .contains(&DiagnosticOverflowReason::InlineDetailLimit)
    );
    Ok(())
}

fn preview_withheld_marker(code: &str, source: &str) -> tower_lsp_server::ls_types::Diagnostic {
    tower_lsp_server::ls_types::Diagnostic {
        severity: Some(tower_lsp_server::ls_types::DiagnosticSeverity::HINT),
        code: Some(tower_lsp_server::ls_types::NumberOrString::String(
            code.to_string(),
        )),
        source: Some(source.to_string()),
        message: "preview: 1 preview python finding(s) not shown".to_string(),
        data: Some(serde_json::json!({"kind": "preview_findings_withheld"})),
        ..Default::default()
    }
}

/// #11296: the passive preview-withheld marker neither consumes a budget
/// slot nor crowds out an eligible diagnostic, and the cap behavior for
/// eligible findings is unchanged.
#[test]
fn preview_withheld_marker_is_budget_exempt() -> Result<(), String> {
    let uri = "file:///workspace/a.py"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))?;
    let eligible = |id: &str| tower_lsp_server::ls_types::Diagnostic {
        data: Some(serde_json::json!({
            "diagnostic_id": id,
            "delivery_eligible": true,
        })),
        ..Default::default()
    };
    let code = crate::lsp::diagnostic_catalog::DIAGNOSTIC_PREVIEW_WITHHELD_CODE;
    let marker = preview_withheld_marker(code, "ripr");
    let budget = DiagnosticBudget {
        max_items_per_document: 1,
        max_items_per_workspace_response: 1,
        ..DiagnosticBudget::default()
    };
    let diagnostics = std::collections::BTreeMap::from([(
        uri.clone(),
        vec![
            marker.clone(),
            eligible("finding:one"),
            eligible("finding:two"),
        ],
    )]);
    let selection =
        DiagnosticDeliverySelection::evaluate(&diagnostics, &budget, "profile", "evidence");
    let DiagnosticDeliveryOutcome::Applied { result, .. } = &selection.outcome else {
        return Err("expected an applied selection".to_string());
    };
    if result.total_canonical_items != 2 || result.eligible_items != 2 {
        return Err(format!("marker must not be a budget item: {result:?}"));
    }
    if result.selected.len() != 1 || result.omitted.len() != 1 {
        return Err(format!(
            "eligible cap behavior must be unchanged: {result:?}"
        ));
    }
    let served = selection.diagnostics_for_document(uri.as_str(), &diagnostics[&uri]);
    let markers = served.iter().filter(|d| d.code == marker.code).count();
    let omissions = served
        .iter()
        .filter(|d| {
            d.code
                == Some(tower_lsp_server::ls_types::NumberOrString::String(
                    crate::lsp::diagnostic_catalog::DIAGNOSTIC_BUDGET_OMITTED_CODE.to_string(),
                ))
        })
        .count();
    if served.len() != 3 || markers != 1 || omissions != 1 {
        return Err(format!(
            "one eligible plus the marker plus the omission disclosure expected: {served:?}"
        ));
    }

    // The marker alone is still served (zero budget items).
    let alone = std::collections::BTreeMap::from([(uri.clone(), vec![marker.clone()])]);
    let selection = DiagnosticDeliverySelection::evaluate(&alone, &budget, "profile", "evidence");
    if selection
        .diagnostics_for_document(uri.as_str(), &alone[&uri])
        .len()
        != 1
    {
        return Err("a lone marker must be served".to_string());
    }

    // Negative controls: a lookalike code or a foreign source gets no
    // exemption and stays profile-filtered like any unstamped diagnostic.
    for (control_code, source) in [
        ("ripr-diagnostic-preview-withheld-x", "ripr"),
        (code, "other"),
    ] {
        let control = std::collections::BTreeMap::from([(
            uri.clone(),
            vec![preview_withheld_marker(control_code, source)],
        )]);
        let selection =
            DiagnosticDeliverySelection::evaluate(&control, &budget, "profile", "evidence");
        if !selection
            .diagnostics_for_document(uri.as_str(), &control[&uri])
            .is_empty()
        {
            return Err(format!("{control_code}/{source} must not be exempt"));
        }
    }
    Ok(())
}

#[test]
fn profile_filtered_items_never_consume_the_budget() -> Result<(), String> {
    let mut filtered = item("gap:filtered", "src/a.rs", key(0, 0, 0), 10);
    filtered.eligibility = DiagnosticBudgetEligibility::ProfileFiltered;
    let result = evaluate_diagnostic_budget(
        [
            filtered,
            item("gap:actionable", "src/b.rs", key(1, 1, 1), 10),
        ],
        &DiagnosticBudget {
            max_items_per_document: 1,
            max_items_per_workspace_response: 1,
            max_serialized_bytes: 10,
            max_inline_detail_bytes: 10,
        },
        "snapshot:s1:profile:actionable",
        "evidence:e1",
    )
    .map_err(|error| error.to_string())?;
    assert_eq!(
        result.selected_ids().collect::<Vec<_>>(),
        vec!["gap:actionable"]
    );
    assert!(!result.overflowed);
    assert_eq!(result.total_canonical_items, 2);
    assert_eq!(result.eligible_items, 1);
    Ok(())
}

#[test]
fn invalid_budget_is_fail_closed() {
    let error = DiagnosticBudget {
        max_items_per_document: 0,
        ..DiagnosticBudget::default()
    }
    .validate();
    assert_eq!(
        error,
        Err(DiagnosticBudgetError::ZeroLimit("max_items_per_document"))
    );
}

fn fat_diagnostic(id: &str, message: &str) -> tower_lsp_server::ls_types::Diagnostic {
    tower_lsp_server::ls_types::Diagnostic {
        severity: Some(tower_lsp_server::ls_types::DiagnosticSeverity::WARNING),
        code: Some(tower_lsp_server::ls_types::NumberOrString::String(
            "ripr.finding.weakly_exposed".to_string(),
        )),
        source: Some("ripr".to_string()),
        message: message.to_string(),
        data: Some(serde_json::json!({
            "diagnostic_id": id,
            "delivery_eligible": true,
        })),
        ..Default::default()
    }
}

fn served_serialized_bytes(served: &[tower_lsp_server::ls_types::Diagnostic]) -> usize {
    served
        .iter()
        .map(|diagnostic| serde_json::to_vec(diagnostic).map_or(usize::MAX, |bytes| bytes.len()))
        .fold(0usize, usize::saturating_add)
}

fn is_omission_disclosure(diagnostic: &tower_lsp_server::ls_types::Diagnostic) -> bool {
    diagnostic.code
        == Some(tower_lsp_server::ls_types::NumberOrString::String(
            crate::lsp::diagnostic_catalog::DIAGNOSTIC_BUDGET_OMITTED_CODE.to_string(),
        ))
}

/// A lone diagnostic larger than the serialized budget is omitted (not
/// selected as an "exception") and the served payload is only the bounded
/// omission disclosure.
#[test]
fn lone_oversized_diagnostic_is_omitted_and_served_payload_stays_bounded() -> Result<(), String> {
    let uri = "file:///workspace/src/huge.rs"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))?;
    let diagnostics = vec![fat_diagnostic("finding:huge", &"x".repeat(200 * 1024))];
    let by_uri = std::collections::BTreeMap::from([(uri.clone(), diagnostics.clone())]);
    let selection = DiagnosticDeliverySelection::evaluate(
        &by_uri,
        &DiagnosticBudget::default(),
        "snapshot:huge",
        "evidence:huge",
    );
    let DiagnosticDeliveryOutcome::Applied { result, .. } = &selection.outcome else {
        return Err("expected an applied selection".to_string());
    };
    assert!(
        result.selected.is_empty(),
        "oversized item must not be selected"
    );
    assert_eq!(result.omitted.len(), 1);
    assert_eq!(
        result.omitted[0].reason,
        OmittedDiagnosticReason::SerializedByteLimit
    );
    let served = selection.diagnostics_for_document(uri.as_str(), &diagnostics);
    assert_eq!(served.len(), 1, "only the omission disclosure is served");
    assert!(is_omission_disclosure(&served[0]));
    let bytes = served_serialized_bytes(&served);
    assert!(
        bytes <= DEFAULT_MAX_SERIALIZED_BYTES,
        "served payload {bytes} exceeds the serialized budget"
    );
    Ok(())
}

/// Exempt markers and the omission disclosure are diagnostics on the wire:
/// the transport bound covers them together with the selected evidence. A
/// finding set whose raw payload is far over the budget still serves a
/// payload at or under it, keeps the marker, and discloses the omission.
#[test]
fn served_payload_with_marker_and_omission_fits_the_byte_budget() -> Result<(), String> {
    let uri = "file:///workspace/src/a.rs"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))?;
    let mut diagnostics = (0..50)
        .map(|index| fat_diagnostic(&format!("finding:{index:02}"), &"é".repeat(1024)))
        .collect::<Vec<_>>();
    let marker_code = crate::lsp::diagnostic_catalog::DIAGNOSTIC_PREVIEW_WITHHELD_CODE;
    diagnostics.push(preview_withheld_marker(marker_code, "ripr"));
    let by_uri = std::collections::BTreeMap::from([(uri.clone(), diagnostics.clone())]);
    let selection = DiagnosticDeliverySelection::evaluate(
        &by_uri,
        &DiagnosticBudget::default(),
        "snapshot:wide",
        "evidence:wide",
    );
    let served = selection.diagnostics_for_document(uri.as_str(), &diagnostics);
    let bytes = served_serialized_bytes(&served);
    assert!(
        bytes <= DEFAULT_MAX_SERIALIZED_BYTES,
        "served payload {bytes} exceeds the serialized budget"
    );
    assert!(
        served.iter().any(|diagnostic| diagnostic.code
            == Some(tower_lsp_server::ls_types::NumberOrString::String(
                marker_code.to_string()
            ))),
        "the exempt marker is still served"
    );
    assert!(
        served.iter().any(is_omission_disclosure),
        "the omission disclosure is served"
    );
    assert!(
        served
            .iter()
            .filter(|diagnostic| !is_omission_disclosure(diagnostic))
            .all(|diagnostic| diagnostic.message.len() < 200 * 1024),
        "no oversized payload slipped through"
    );
    Ok(())
}

/// The byte clamp re-measures exact wire bytes, so it can drop an item the
/// selection admitted (the selection measure deliberately ignores the
/// session-width `evidence_identity` member). The served disclosure must name
/// what was actually served, not the pre-clamp selection.
#[test]
fn byte_clamped_disclosure_counts_match_the_served_payload() -> Result<(), String> {
    let uri = "file:///workspace/src/reconcile.rs"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))?;
    let diagnostics = (0..3)
        .map(|index| {
            let mut diagnostic = fat_diagnostic(&format!("finding:{index}"), &"x".repeat(2048));
            if let Some(data) = diagnostic
                .data
                .as_mut()
                .and_then(|value| value.as_object_mut())
            {
                data.insert(
                    "evidence_identity".to_string(),
                    serde_json::json!("y".repeat(1024)),
                );
            }
            diagnostic
        })
        .collect::<Vec<_>>();
    let by_uri = std::collections::BTreeMap::from([(uri.clone(), diagnostics.clone())]);
    let budget = DiagnosticBudget {
        max_items_per_document: 2,
        max_serialized_bytes: 4608,
        ..DiagnosticBudget::default()
    };
    let selection = DiagnosticDeliverySelection::evaluate(
        &by_uri,
        &budget,
        "snapshot:reconcile",
        "evidence:reconcile",
    );
    let served = selection.diagnostics_for_document(uri.as_str(), &diagnostics);
    let regular = served
        .iter()
        .filter(|diagnostic| !is_omission_disclosure(diagnostic))
        .count();
    assert_eq!(
        regular, 1,
        "the exact wire bound admits one item: {served:?}"
    );
    let disclosure = served
        .last()
        .filter(|diagnostic| is_omission_disclosure(diagnostic))
        .ok_or_else(|| format!("expected an omission disclosure: {served:?}"))?;
    let data = disclosure.data.as_ref().ok_or("missing disclosure data")?;
    assert_eq!(data["selected_count"], serde_json::json!(regular));
    assert_eq!(data["omitted_count"], serde_json::json!(2));
    assert_eq!(data["total_count"], serde_json::json!(3));
    Ok(())
}

/// When the budget selected every eligible item but the exact wire bytes do
/// not fit, the clamp itself becomes the omission: the served payload gains a
/// disclosure naming the dropped item instead of silently losing it.
#[test]
fn byte_clamp_synthesizes_a_disclosure_when_the_budget_omitted_nothing() -> Result<(), String> {
    let uri = "file:///workspace/src/synthesize.rs"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))?;
    let diagnostics = (0..3)
        .map(|index| {
            let mut diagnostic = fat_diagnostic(&format!("finding:{index}"), &"x".repeat(2048));
            if let Some(data) = diagnostic
                .data
                .as_mut()
                .and_then(|value| value.as_object_mut())
            {
                data.insert(
                    "evidence_identity".to_string(),
                    serde_json::json!("y".repeat(1024)),
                );
            }
            diagnostic
        })
        .collect::<Vec<_>>();
    let by_uri = std::collections::BTreeMap::from([(uri.clone(), diagnostics.clone())]);
    let budget = DiagnosticBudget {
        max_serialized_bytes: 8000,
        ..DiagnosticBudget::default()
    };
    let selection = DiagnosticDeliverySelection::evaluate(
        &by_uri,
        &budget,
        "snapshot:synthesize",
        "evidence:synthesize",
    );
    let DiagnosticDeliveryOutcome::Applied { result, .. } = &selection.outcome else {
        return Err("expected an applied selection".to_string());
    };
    assert_eq!(result.selected.len(), 3, "the measured budget selects all");
    assert!(result.omitted.is_empty());
    let served = selection.diagnostics_for_document(uri.as_str(), &diagnostics);
    let regular = served
        .iter()
        .filter(|diagnostic| !is_omission_disclosure(diagnostic))
        .count();
    assert_eq!(regular, 2, "exact wire bytes admit two items: {served:?}");
    let disclosure = served
        .last()
        .filter(|diagnostic| is_omission_disclosure(diagnostic))
        .ok_or_else(|| format!("the dropped item must be disclosed: {served:?}"))?;
    let data = disclosure.data.as_ref().ok_or("missing disclosure data")?;
    assert_eq!(data["selected_count"], serde_json::json!(2));
    assert_eq!(data["omitted_count"], serde_json::json!(1));
    assert_eq!(data["total_count"], serde_json::json!(3));
    Ok(())
}

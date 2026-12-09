#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;
use crate::output::first_pr::{
    MANUAL_RECEIPT_LABEL, MANUAL_VERIFY_LABEL, RECEIPT_AFTER_VERIFY_LABEL, VERIFY_AFTER_EDIT_LABEL,
};

/// gate-decision.md: a backslash does not escape a backtick inside a
/// code span, so the span delimiter must outgrow the text's backticks,
/// and `|` stays literal outside a table cell.
#[test]
fn repair_target_code_spans_contain_backtick_text() {
    let mut out = String::new();
    push_repair_target(
        &mut out,
        Some(&GateRepairTarget::RelatedTest {
            name: "t` @octocat <img src=x onerror=alert(1)>".to_string(),
            file: "tests/a|b.rs".to_string(),
            line: 7,
        }),
    );
    assert_eq!(
        out,
        "  - Near test: ``t` @octocat <img src=x onerror=alert(1)>`` at `tests/a|b.rs:7`\n"
    );
}

fn route_with_repair(repair_command: Option<&str>) -> GateRepairRoute {
    GateRepairRoute {
        canonical_gap_id: Some("gap:shared".to_string()),
        seam_id: Some("seam-a".to_string()),
        classification: Some("weakly_gripped".to_string()),
        changed_owner: Some("pricing::discounted_total".to_string()),
        changed_behavior: Some("amount >= discount_threshold".to_string()),
        missing_discriminator: Some("amount == discount_threshold".to_string()),
        repair_target: None,
        test_intent: Some("Assert the equality boundary.".to_string()),
        repair_command: repair_command.map(ToString::to_string),
        analysis_outcome_command: None,
        verify_command: Some("ripr agent verify --root . --json".to_string()),
        receipt_command: None,
        inspection_command: Some("ripr agent brief --root . --seam-id seam-a --json".to_string()),
        authority_boundary: "static_ripr_evidence_only".to_string(),
        limitation: None,
    }
}

/// #3906: the gate Markdown leads a route that carries the repair start
/// with it, and JSON keeps the field (null when absent).
///
/// F60-14: the start, the test to add and the after phase read as one
/// transaction, and verify and receipt follow as the manual alternative
/// under the shared labels. Without a start, both are labelled as steps
/// after the test edit and the prompt's verify sentence stays.
#[test]
fn repair_route_leads_with_the_repair_start_when_carried() -> Result<(), String> {
    let command = "ripr agent repair --root . --seam-id seam-a --phase before";
    let prompt = format!("Write one focused Rust test. {LLM_PROMPT_VERIFY_SENTENCE}");
    let mut carried = route_with_repair(Some(command));
    carried.test_intent = Some(prompt.clone());
    carried.receipt_command = Some("ripr agent receipt --root . --json".to_string());
    let mut with = String::new();
    push_repair_route(&mut with, &carried, true);
    let at = |needle: &str| {
        with.find(needle)
            .ok_or_else(|| format!("missing `{needle}`:\n{with}"))
    };
    let start = at(&format!("  - Start repair: `{command}`\n"))?;
    let add = at("  - Add: Write one focused Rust test.\n")?;
    let after = at(&format!(
        "  - {REPAIR_AFTER_PHASE_LABEL}: {REPAIR_AFTER_PHASE_STEP}\n"
    ))?;
    let verify = at(&format!("  - {MANUAL_VERIFY_LABEL}: `"))?;
    let receipt = at(&format!("  - {MANUAL_RECEIPT_LABEL}: `"))?;
    if !(start < add && add < after && after < verify && verify < receipt) {
        return Err(format!("the transaction must read in order:\n{with}"));
    }
    for peer in [
        "  - Verify:",
        "  - Receipt:",
        LLM_PROMPT_VERIFY_SENTENCE,
        VERIFY_AFTER_EDIT_LABEL,
    ] {
        if with.contains(peer) {
            return Err(format!(
                "`{peer}` must not render beside the start:\n{with}"
            ));
        }
    }

    let mut bare = route_with_repair(None);
    bare.test_intent = Some(prompt.clone());
    bare.receipt_command = carried.receipt_command.clone();
    let mut without = String::new();
    push_repair_route(&mut without, &bare, true);
    if without.contains("Start repair")
        || without.contains(&format!("  - {REPAIR_AFTER_PHASE_LABEL}: "))
    {
        return Err(format!("no repair start without the field:\n{without}"));
    }
    for expected in [
        format!("  - Add: {prompt}\n"),
        format!("  - {VERIFY_AFTER_EDIT_LABEL}: `"),
        format!("  - {RECEIPT_AFTER_VERIFY_LABEL}: `"),
    ] {
        if !without.contains(&expected) {
            return Err(format!("missing `{expected}`:\n{without}"));
        }
    }
    if without.contains("without a repair attempt") {
        return Err(format!("no manual label without a start:\n{without}"));
    }
    if repair_route_json(&route_with_repair(None)).get("repair_command") != Some(&Value::Null) {
        return Err("JSON must carry repair_command as null when absent".to_string());
    }
    if repair_route_json(&carried).get("test_intent") != Some(&Value::String(prompt)) {
        return Err("JSON must keep the prompt's verify sentence".to_string());
    }
    Ok(())
}

#[test]
fn proposed_target_markdown_names_kind_file_and_owner() {
    let mut out = String::new();
    push_repair_target(
        &mut out,
        Some(&GateRepairTarget::Proposed {
            proposal_kind: "integration".to_string(),
            file: "tests/loyalty_price.rs".to_string(),
            owner: "pricing::loyalty_price".to_string(),
        }),
    );
    assert_eq!(
        out,
        "  - Proposed test: `integration` in `tests/loyalty_price.rs` (owner `pricing::loyalty_price`)\n"
    );
}

#[test]
fn production_caller_target_markdown_preserves_explicit_location() -> Result<(), String> {
    let mut rendered = String::new();
    let targets = [
        GateRepairTarget::ProductionCaller {
            owner: "foo::dispatch".to_string(),
            file: Some("crates/foo/src/lib.rs".to_string()),
            line: Some(88),
        },
        GateRepairTarget::ProductionCaller {
            owner: "foo::dispatch_file_only".to_string(),
            file: Some("crates/foo/src/lib.rs".to_string()),
            line: None,
        },
        GateRepairTarget::ProductionCaller {
            owner: "foo::dispatch_line_only".to_string(),
            file: None,
            line: Some(89),
        },
        GateRepairTarget::ProductionCaller {
            owner: "foo::dispatch_without_location".to_string(),
            file: None,
            line: None,
        },
    ];

    for target in &targets {
        push_repair_target(&mut rendered, Some(target));
    }
    push_repair_target(&mut rendered, None);

    let expected = concat!(
        "  - Production caller: `foo::dispatch` at `crates/foo/src/lib.rs:88`\n",
        "  - Production caller: `foo::dispatch_file_only` at `crates/foo/src/lib.rs`\n",
        "  - Production caller: `foo::dispatch_line_only` at line `89`\n",
        "  - Production caller: `foo::dispatch_without_location`\n",
    );
    if rendered == expected {
        Ok(())
    } else {
        Err(format!(
            "production caller Markdown mismatch: actual={rendered:?} expected={expected:?}"
        ))
    }
}

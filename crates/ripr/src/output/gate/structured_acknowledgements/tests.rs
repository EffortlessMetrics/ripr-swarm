#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

#[test]
fn equivalent_root_spellings_match_gate_root() -> Result<(), String> {
    let ledger = StructuredAcknowledgementLedger {
        root: Some("repo".to_string()),
        records: Vec::new(),
    };
    validate_ledger_root(&ledger, "./repo", "ledger.toml")?;
    Ok(())
}

#[test]
fn duplicate_ids_fail_closed() -> Result<(), String> {
    let text = r#"
schema_version = 1
[[acknowledgements]]
acknowledgement_id = "dup"
canonical_gap_id = "gap:a"
reason = "r"
actor = "a"
created_at = "2026-01-01"
[[acknowledgements]]
acknowledgement_id = "dup"
canonical_gap_id = "gap:b"
reason = "r"
actor = "a"
created_at = "2026-01-01"
"#;
    let err = load_structured_acknowledgements_from_text(text, "ledger.toml")
        .err()
        .ok_or_else(|| "expected duplicate failure".to_string())?;
    assert!(err.contains("duplicate acknowledgement_id"));
    Ok(())
}

#[test]
fn scoped_match_respects_max_matches() -> Result<(), String> {
    let text = r#"
schema_version = 1
[[acknowledgements]]
acknowledgement_id = "one"
canonical_gap_id = "gap:a"
reason = "r"
actor = "a"
created_at = "2026-01-01"
max_matches = 1
"#;
    let ledger = load_structured_acknowledgements_from_text(text, "ledger.toml")?;
    let mut counters = MatchCounters::default();
    let first = resolve_candidate_acknowledgement(
        Some(&ledger),
        &mut counters,
        "2026-06-01",
        "/repo",
        Some("gap:a"),
        None,
        None,
        None,
        true,
    );
    assert!(matches!(first, CandidateAcknowledgement::Applied(_)));
    let second = resolve_candidate_acknowledgement(
        Some(&ledger),
        &mut counters,
        "2026-06-01",
        "/repo",
        Some("gap:a"),
        None,
        None,
        None,
        true,
    );
    assert!(matches!(
        second,
        CandidateAcknowledgement::Limitation { .. }
    ));
    Ok(())
}

fn resolve_for_gap_a(
    ledger: &StructuredAcknowledgementLedger,
    counters: &mut MatchCounters,
    legacy_label: Option<&str>,
) -> CandidateAcknowledgement {
    resolve_candidate_acknowledgement(
        Some(ledger),
        counters,
        "2026-06-01",
        "/repo",
        Some("gap:a"),
        None,
        None,
        legacy_label,
        true,
    )
}

fn two_row_ledger(first: &str, second: &str) -> Result<StructuredAcknowledgementLedger, String> {
    let text = format!(
        r#"
schema_version = 1
[[acknowledgements]]
acknowledgement_id = "first"
canonical_gap_id = "gap:a"
reason = "r"
actor = "a"
created_at = "2026-01-01"
{first}
[[acknowledgements]]
acknowledgement_id = "second"
canonical_gap_id = "gap:a"
reason = "r"
actor = "a"
created_at = "2026-01-01"
{second}
"#
    );
    load_structured_acknowledgements_from_text(&text, "ledger.toml")
}

fn applied_id(result: &CandidateAcknowledgement) -> Result<&str, String> {
    match result {
        CandidateAcknowledgement::Applied(applied) => Ok(applied.acknowledgement_id.as_str()),
        other => Err(format!(
            "expected an applied acknowledgement, got {other:?}"
        )),
    }
}

#[test]
fn renewed_row_wins_over_an_earlier_expired_row() -> Result<(), String> {
    let ledger = two_row_ledger(
        r#"expires_at = "2026-03-01""#,
        r#"expires_at = "2026-12-31""#,
    )?;
    let mut counters = MatchCounters::default();
    let result = resolve_for_gap_a(&ledger, &mut counters, None);
    assert_eq!(applied_id(&result)?, "second");
    assert_eq!(counters.count("first"), 0);
    assert_eq!(counters.count("second"), 1);
    Ok(())
}

#[test]
fn valid_row_wins_regardless_of_order_against_an_expired_row() -> Result<(), String> {
    let ledger = two_row_ledger(
        r#"expires_at = "2026-12-31""#,
        r#"expires_at = "2026-03-01""#,
    )?;
    let mut counters = MatchCounters::default();
    let result = resolve_for_gap_a(&ledger, &mut counters, None);
    assert_eq!(applied_id(&result)?, "first");
    assert_eq!(counters.count("second"), 0);
    Ok(())
}

#[test]
fn renewed_row_wins_over_an_earlier_exhausted_row() -> Result<(), String> {
    let ledger = two_row_ledger("max_matches = 1", "max_matches = 1")?;
    let mut counters = MatchCounters::default();
    let first = resolve_for_gap_a(&ledger, &mut counters, None);
    assert_eq!(applied_id(&first)?, "first");
    let second = resolve_for_gap_a(&ledger, &mut counters, None);
    assert_eq!(applied_id(&second)?, "second");
    let third = resolve_for_gap_a(&ledger, &mut counters, None);
    match third {
        CandidateAcknowledgement::Limitation { kind, detail } => {
            assert_eq!(kind, LIMITATION_OVER_MATCH);
            assert!(
                detail.contains("`first`"),
                "first limitation is kept: {detail}"
            );
        }
        other => return Err(format!("expected over-match limitation, got {other:?}")),
    }
    Ok(())
}

#[test]
fn all_matching_rows_limited_reports_the_first_limitation_not_the_legacy_label()
-> Result<(), String> {
    let ledger = two_row_ledger(
        r#"expires_at = "2026-03-01""#,
        r#"expires_at = "2026-04-01""#,
    )?;
    let mut counters = MatchCounters::default();
    let result = resolve_for_gap_a(&ledger, &mut counters, Some("ripr-waive"));
    match result {
        CandidateAcknowledgement::Limitation { kind, detail } => {
            assert_eq!(kind, LIMITATION_EXPIRED);
            assert!(
                detail.contains("`first`"),
                "first limitation is kept: {detail}"
            );
        }
        other => return Err(format!("expected expired limitation, got {other:?}")),
    }
    assert_eq!(counters.count("first") + counters.count("second"), 0);
    Ok(())
}

/// #21199: the gap id stays the same when `>` becomes `>=` or `!=`, so a row
/// that names the reviewed expression does not carry over to the next change.
#[test]
fn a_row_with_changed_behavior_applies_to_that_expression_only() -> Result<(), String> {
    let ledger = two_row_ledger(
        "changed_behavior = \"used >= 100\"",
        "seam_id = \"another\"",
    )?;
    let resolve = |changed_behavior: Option<&str>| {
        resolve_candidate_acknowledgement(
            Some(&ledger),
            &mut MatchCounters::default(),
            "2026-06-01",
            "/repo",
            Some("gap:a"),
            Some("seam"),
            changed_behavior,
            None,
            true,
        )
    };
    assert_eq!(applied_id(&resolve(Some("used >= 100")))?, "first");
    for other in [Some("used > 100"), Some("used != 100"), None] {
        assert_eq!(resolve(other), CandidateAcknowledgement::None, "{other:?}");
    }
    let named = ledger.rows_not_applied("gap:a", Some("seam"), Some("used > 100"), "/repo");
    assert!(
        named.len() == 2
            && named[0].contains("`changed_behavior` is `used >= 100`")
            && named[0].contains("now reads `used > 100`")
            && named[1].contains("`seam_id` is `another`"),
        "{named:?}"
    );
    Ok(())
}

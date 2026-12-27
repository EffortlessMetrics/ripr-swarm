#![cfg(not(ripr_lib_test_skip = "analysis::canonical_gap"))]
use super::*;
use crate::analysis::seams::{ExpectedSink, RepoSeam, SeamGripClass};
use crate::analysis::test_grip_evidence::TestGripEvidence;
use crate::domain::{
    Confidence, DiscriminatorShape, MissingDiscriminatorFact, StageEvidence, StageState,
};
use std::collections::BTreeMap;

fn stage(state: StageState) -> StageEvidence {
    StageEvidence::new(state, Confidence::Medium, "test stage")
}

fn classified_gap(owner: &str, line: usize, missing: &str) -> ClassifiedSeam {
    classified_gap_with_expression(owner, line, "amount >= threshold", missing)
}

fn classified_gap_with_file(
    file: &str,
    owner: &str,
    line: usize,
    expression: &str,
    missing: &str,
) -> ClassifiedSeam {
    let seam = RepoSeam::new(
        file,
        owner,
        SeamKind::PredicateBoundary,
        line * 10,
        line,
        expression,
        RequiredDiscriminator::BoundaryValue {
            description: "distance > 10".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests: Vec::new(),
        reach: stage(StageState::Yes),
        unresolved_reach_limit: None,
        activate: stage(StageState::Yes),
        propagate: stage(StageState::Yes),
        observe: stage(StageState::Yes),
        discriminate: stage(StageState::Weak),
        observed_values: Vec::new(),
        missing_discriminators: vec![MissingDiscriminatorFact::equality_spelled(
            missing.to_string(),
            "missing equality boundary".to_string(),
            None,
        )],
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
        statically_contradicted_related_tests: 0,
    };
    ClassifiedSeam {
        seam,
        evidence,
        class: SeamGripClass::WeaklyGripped,
    }
}

fn classified_gap_with_expression(
    owner: &str,
    line: usize,
    expression: &str,
    missing: &str,
) -> ClassifiedSeam {
    let seam = RepoSeam::new(
        "src/pricing.rs",
        owner,
        SeamKind::PredicateBoundary,
        line * 10,
        line,
        expression,
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests: Vec::new(),
        reach: stage(StageState::Yes),
        unresolved_reach_limit: None,
        activate: stage(StageState::Yes),
        propagate: stage(StageState::Yes),
        observe: stage(StageState::Yes),
        discriminate: stage(StageState::Weak),
        observed_values: Vec::new(),
        missing_discriminators: vec![MissingDiscriminatorFact::equality_spelled(
            missing.to_string(),
            "missing equality boundary".to_string(),
            None,
        )],
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
        statically_contradicted_related_tests: 0,
    };
    ClassifiedSeam {
        seam,
        evidence,
        class: SeamGripClass::WeaklyGripped,
    }
}

fn classified_match_arm_gap(owner: &str, line: usize, arm: &str) -> ClassifiedSeam {
    let seam = RepoSeam::new(
        "src/parser.rs",
        owner,
        SeamKind::MatchArm,
        line * 10,
        line,
        arm,
        RequiredDiscriminator::MatchArmTaken {
            arm: arm.to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests: Vec::new(),
        reach: stage(StageState::Yes),
        unresolved_reach_limit: None,
        activate: stage(StageState::Unknown),
        propagate: stage(StageState::Yes),
        observe: stage(StageState::Yes),
        discriminate: stage(StageState::Yes),
        observed_values: Vec::new(),
        missing_discriminators: Vec::new(),
        statically_contradicted_related_tests: 0,
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
    };
    ClassifiedSeam {
        seam,
        evidence,
        class: SeamGripClass::ActivationUnknown,
    }
}

#[test]
fn canonical_gap_id_is_stable_across_line_movement() -> Result<(), String> {
    let before = classified_gap("pricing::discounted_total", 88, "amount == threshold");
    let after = classified_gap("pricing::discounted_total", 118, "amount == threshold");

    assert_ne!(before.seam.id(), after.seam.id());
    let before_gap =
        canonical_gap_identity(&before).ok_or_else(|| "missing before gap".to_string())?;
    let after_gap =
        canonical_gap_identity(&after).ok_or_else(|| "missing after gap".to_string())?;
    assert_eq!(before_gap.id, after_gap.id);
    assert_eq!(before_gap.owner, "pricing::discounted_total");
    assert_eq!(before_gap.flow_sink, "return_value");
    assert_eq!(before_gap.assertion_shape, "exact_return_value");
    Ok(())
}

#[test]
fn canonical_gap_id_survives_a_file_move_for_file_qualified_owners() -> Result<(), String> {
    let before = classified_gap_with_file(
        "src/lib.rs",
        "src/lib.rs::clip_distance",
        88,
        "distance > 10",
        "10 (equality boundary)",
    );
    let after = classified_gap_with_file(
        "src/metrics.rs",
        "src/metrics.rs::clip_distance",
        1377,
        "distance > 10",
        "10 (equality boundary)",
    );
    assert_ne!(before.seam.id(), after.seam.id());
    let before_gap =
        canonical_gap_identity(&before).ok_or_else(|| "missing before gap".to_string())?;
    let after_gap =
        canonical_gap_identity(&after).ok_or_else(|| "missing after gap".to_string())?;
    assert_eq!(before_gap.id, after_gap.id);
    assert_eq!(before_gap.owner, "src/lib.rs::clip_distance");
    assert_eq!(after_gap.owner, "src/metrics.rs::clip_distance");
    Ok(())
}

#[test]
fn canonical_gap_id_changes_when_a_moved_file_gains_a_new_gap() -> Result<(), String> {
    let reviewed = classified_gap_with_file(
        "src/lib.rs",
        "src/lib.rs::clip_distance",
        5,
        "distance > 10",
        "10 (equality boundary)",
    );
    let added = classified_gap_with_file(
        "src/metrics.rs",
        "src/metrics.rs::clip_distance",
        8,
        "distance < 10",
        "-10 (equality boundary)",
    );
    let reviewed_gap = canonical_gap_identity(&reviewed)
        .ok_or_else(|| "missing reviewed gap".to_string())?;
    let added_gap =
        canonical_gap_identity(&added).ok_or_else(|| "missing added gap".to_string())?;
    assert_ne!(reviewed_gap.id, added_gap.id);
    Ok(())
}

#[test]
fn baseline_gap_identity_aliases_add_a_file_free_rust_check_gap_id() -> Result<(), String> {
    let file_bound = "gap:rust:src/lib.rs:clip_distance:predicate_boundary:predicate:10";
    let aliases = baseline_gap_identity_aliases(file_bound);
    assert!(aliases.iter().any(|alias| alias == file_bound));
    assert!(
        aliases
            .iter()
            .any(|alias| alias == "gap:rust:clip_distance:predicate_boundary:predicate:10")
    );
    Ok(())
}

#[test]
fn canonical_gap_id_ignores_expression_locator_text() -> Result<(), String> {
    let before = classified_gap_with_expression(
        "pricing::discounted_total",
        88,
        "amount >= threshold",
        "amount == threshold",
    );
    let after = classified_gap_with_expression(
        "pricing::discounted_total",
        118,
        "(amount) >= threshold",
        "amount == threshold",
    );

    assert_ne!(before.seam.id(), after.seam.id());
    let before_gap =
        canonical_gap_identity(&before).ok_or_else(|| "missing before gap".to_string())?;
    let after_gap =
        canonical_gap_identity(&after).ok_or_else(|| "missing after gap".to_string())?;
    assert_eq!(before_gap.id, after_gap.id);
    Ok(())
}

#[test]
fn canonical_gap_id_changes_when_missing_discriminator_changes() -> Result<(), String> {
    let equality = classified_gap("pricing::discounted_total", 88, "amount == threshold");
    let payload = classified_gap("pricing::discounted_total", 89, "exact discount payload");
    let equality_gap =
        canonical_gap_identity(&equality).ok_or_else(|| "missing equality gap".to_string())?;
    let payload_gap =
        canonical_gap_identity(&payload).ok_or_else(|| "missing payload gap".to_string())?;
    assert_ne!(equality_gap.id, payload_gap.id);
    Ok(())
}

#[test]
fn canonical_gap_id_sorts_multiple_missing_discriminators() -> Result<(), String> {
    let mut first = classified_gap("pricing::discounted_total", 88, "amount == threshold");
    first.evidence.missing_discriminators = vec![
        MissingDiscriminatorFact {
            value: "exact discount payload".to_string(),
            reason: "missing payload".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        },
        MissingDiscriminatorFact {
            value: "amount == threshold".to_string(),
            reason: "missing equality boundary".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Boundary,
            drafted_boundary: None,
        },
    ];
    let mut second = classified_gap("pricing::discounted_total", 118, "amount == threshold");
    second.evidence.missing_discriminators = vec![
        MissingDiscriminatorFact {
            value: "amount == threshold".to_string(),
            reason: "missing equality boundary".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Boundary,
            drafted_boundary: None,
        },
        MissingDiscriminatorFact {
            value: "exact discount payload".to_string(),
            reason: "missing payload".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        },
    ];

    let first_gap =
        canonical_gap_identity(&first).ok_or_else(|| "missing first gap".to_string())?;
    let second_gap =
        canonical_gap_identity(&second).ok_or_else(|| "missing second gap".to_string())?;

    assert_eq!(first_gap.id, second_gap.id);
    assert_eq!(
        first_gap.missing_discriminator,
        "amount == threshold | exact discount payload"
    );
    Ok(())
}

#[test]
fn canonical_gap_id_uses_required_discriminator_when_missing_fact_is_absent() -> Result<(), String>
{
    let mut entry = classified_gap("pricing::discounted_total", 88, "amount == threshold");
    entry.evidence.missing_discriminators.clear();

    let gap = canonical_gap_identity(&entry).ok_or_else(|| "missing gap".to_string())?;

    assert_eq!(gap.missing_discriminator, "amount >= threshold");
    Ok(())
}

#[test]
fn canonical_gap_id_distinguishes_same_function_name_in_different_modules() -> Result<(), String> {
    let pricing = classified_gap("pricing::discount", 88, "amount == threshold");
    let billing = classified_gap("billing::discount", 88, "amount == threshold");
    let pricing_gap =
        canonical_gap_identity(&pricing).ok_or_else(|| "missing pricing gap".to_string())?;
    let billing_gap =
        canonical_gap_identity(&billing).ok_or_else(|| "missing billing gap".to_string())?;
    assert_ne!(pricing_gap.id, billing_gap.id);
    Ok(())
}

#[test]
fn canonical_gap_id_distinguishes_different_match_arm_discriminators() -> Result<(), String> {
    let zero = classified_match_arm_gap("parser::parse_format", 42, "OutputFormat::Json =>");
    let markdown = classified_match_arm_gap("parser::parse_format", 43, "OutputFormat::Md =>");

    let zero_gap = canonical_gap_identity(&zero).ok_or_else(|| "missing zero gap".to_string())?;
    let markdown_gap =
        canonical_gap_identity(&markdown).ok_or_else(|| "missing markdown gap".to_string())?;

    assert_ne!(zero_gap.id, markdown_gap.id);
    assert_eq!(zero_gap.missing_discriminator, "OutputFormat::Json =>");
    assert_eq!(markdown_gap.missing_discriminator, "OutputFormat::Md =>");
    assert_eq!(zero_gap.assertion_shape, "match_result");
    Ok(())
}

#[test]
fn canonical_gap_id_groups_same_match_arm_across_line_movement() -> Result<(), String> {
    let before = classified_match_arm_gap("parser::parse_format", 42, "OutputFormat::Json =>");
    let after = classified_match_arm_gap("parser::parse_format", 88, "OutputFormat::Json =>");

    assert_ne!(before.seam.id(), after.seam.id());
    let before_gap =
        canonical_gap_identity(&before).ok_or_else(|| "missing before gap".to_string())?;
    let after_gap =
        canonical_gap_identity(&after).ok_or_else(|| "missing after gap".to_string())?;

    assert_eq!(before_gap.id, after_gap.id);
    assert_eq!(before_gap.seam_kind, "match_arm");
    assert_eq!(before_gap.flow_sink, "return_value");
    Ok(())
}

#[test]
fn canonical_gap_identities_report_group_size_for_equivalent_gaps() -> Result<(), String> {
    let first = classified_gap("pricing::discounted_total", 88, "amount == threshold");
    let second = classified_gap("pricing::discounted_total", 118, "amount == threshold");
    let identities = canonical_gap_identities(&[first.clone(), second.clone()]);
    let first_gap = identities
        .get(first.seam.id())
        .ok_or_else(|| "missing first gap".to_string())?;
    let second_gap = identities
        .get(second.seam.id())
        .ok_or_else(|| "missing second gap".to_string())?;
    assert_eq!(first_gap.id, second_gap.id);
    assert_eq!(first_gap.group_size, 2);
    assert_eq!(second_gap.group_size, 2);
    assert_eq!(first_gap.reason, CANONICAL_GAP_REASON);
    Ok(())
}

/// #8166 residual: the `probe:` ID `ripr check` prints re-mints from the
/// seam it names (file, family-from-kind, owner, seam expression), and
/// from no other seam. Two seams sharing those fields share the ID; the
/// resolver caller owns that ambiguity.
#[test]
fn probe_id_names_only_the_seam_it_was_minted_from() {
    let entry = classified_gap("src/pricing.rs::pricing::discounted_total", 88, "x");
    // Mint the ID exactly as the diff probe producer does: the
    // content-addressed fingerprint over sanitized path, family, owner
    // and normalized expression.
    let id = crate::analysis::fingerprint_probe_id(
        "probe",
        &crate::analysis::sanitize_path(entry.seam.file()),
        "predicate",
        entry.seam.owner(),
        &crate::analysis::normalize_rust_expression(entry.seam.expression()),
        1,
    )
    .0;
    assert!(
        probe_id_names_seam(&id, &entry, std::slice::from_ref(&entry)),
        "own probe ID must name its seam: {id}"
    );
    // A fingerprint over a different expression names no seam here.
    let other = classified_gap_with_expression(
        "src/pricing.rs::pricing::discounted_total",
        88,
        "amount < threshold",
        "x",
    );
    assert!(!probe_id_names_seam(
        &id,
        &other,
        std::slice::from_ref(&other)
    ));
    // A stale fingerprint (no seam carries it) names nothing.
    assert!(!probe_id_names_seam(
        "probe:src_pricing.rs:predicate:00000000",
        &entry,
        std::slice::from_ref(&entry)
    ));
    // The duplicate-expression twin shares the re-minted ID: the matcher
    // credits both, so the resolver must refuse as ambiguous.
    let twin = classified_gap("src/pricing.rs::pricing::discounted_total", 99, "x");
    let seams = [entry.clone(), twin.clone()];
    assert!(probe_id_names_seam(&id, &twin, &seams));
}

#[test]
fn line_comment_terminators_do_not_reverse_to_the_other_value() {
    let commented = classified_gap_with_expression(
        "src/pricing.rs::equal",
        88,
        "x == concat!(\"a\", // \"b\",\n        \"c\")",
        "concat value",
    );
    let active = classified_gap_with_expression(
        "src/pricing.rs::equal",
        88,
        "x == concat!(\"a\", //\n        \"b\", \"c\")",
        "concat value",
    );
    // Fixed expected payload hashes use this fixture's path and owner;
    // the old flat payload was shared by both source expressions.
    for prefix in ["probe", "repo-probe"] {
        let old = format!("{prefix}:src_pricing.rs:predicate:e4b79a1b");
        let commented_id = format!("{prefix}:src_pricing.rs:predicate:60ee2017");
        let active_id = format!("{prefix}:src_pricing.rs:predicate:1862f384");
        for (entry, own, other) in [
            (&commented, &commented_id, &active_id),
            (&active, &active_id, &commented_id),
        ] {
            let sole = std::slice::from_ref(entry);
            assert!(
                !probe_id_names_seam(&old, entry, sole),
                "ambiguous old ID must be stale"
            );
            assert!(probe_id_names_seam(own, entry, sole));
            assert!(!probe_id_names_seam(other, entry, sole));
        }
    }
}

/// #8166 review: a sole sharing seam plus an explicit ordinal names
/// nothing for either family. An invented `.999` is stale, and a real
/// `.2` whose second occurrence was seam-filtered (so only the first
/// seam remains) must not resolve to that first seam.
#[test]
fn probe_id_ordinal_must_be_assignable_to_the_seam_set() {
    let entry = classified_gap("src/pricing.rs::pricing::discounted_total", 88, "x");
    let mint = |prefix: &str, ordinal: u32| {
        crate::analysis::fingerprint_probe_id(
            prefix,
            &crate::analysis::sanitize_path(entry.seam.file()),
            "predicate",
            entry.seam.owner(),
            &crate::analysis::normalize_rust_expression(entry.seam.expression()),
            ordinal,
        )
        .0
    };
    let sole = std::slice::from_ref(&entry);
    for prefix in ["probe", "repo-probe"] {
        assert!(probe_id_names_seam(&mint(prefix, 1), &entry, sole));
        assert!(
            !probe_id_names_seam(&mint(prefix, 999), &entry, sole),
            "an invented .999 ordinal must be refused as stale ({prefix})"
        );
        assert!(
            !probe_id_names_seam(&mint(prefix, 2), &entry, sole),
            "a .2 whose second occurrence is seam-filtered must not name the sole remaining seam ({prefix})"
        );
    }
    // Without an ordinal the bare ID still names both seams of a pair,
    // so the resolver refuses it as ambiguous.
    let twin = classified_gap("src/pricing.rs::pricing::discounted_total", 99, "x");
    let pair = [entry.clone(), twin.clone()];
    for prefix in ["probe", "repo-probe"] {
        assert!(probe_id_names_seam(&mint(prefix, 1), &entry, &pair));
        assert!(probe_id_names_seam(&mint(prefix, 1), &twin, &pair));
    }
}

/// #8166 round 3: the two ID families handle explicit ordinals
/// differently. A `repo-probe:` `.2` rank-binds to exactly the second
/// seam (its mint set is the seam set) and `.3` exceeds the set. A
/// diff `probe:` `.2` instead names every sharing seam, so the
/// resolver refuses it as ambiguous rather than rank-binding it to a
/// possibly unchanged seam.
#[test]
fn probe_id_second_ordinal_resolves_to_the_second_seam() {
    let first = classified_gap("src/pricing.rs::pricing::discounted_total", 88, "x");
    let second = classified_gap("src/pricing.rs::pricing::discounted_total", 99, "x");
    let pair = [first.clone(), second.clone()];
    let mint = |prefix: &str, ordinal: u32| {
        crate::analysis::fingerprint_probe_id(
            prefix,
            &crate::analysis::sanitize_path(first.seam.file()),
            "predicate",
            first.seam.owner(),
            &crate::analysis::normalize_rust_expression(first.seam.expression()),
            ordinal,
        )
        .0
    };
    let repo_resolved: Vec<&ClassifiedSeam> = pair
        .iter()
        .filter(|entry| probe_id_names_seam(&mint("repo-probe", 2), entry, &pair))
        .collect();
    assert_eq!(
        repo_resolved.len(),
        1,
        "repo-probe .2 must resolve to exactly one seam"
    );
    assert_eq!(repo_resolved[0].seam.id(), second.seam.id());
    assert!(!probe_id_names_seam(&mint("repo-probe", 3), &first, &pair));
    assert!(!probe_id_names_seam(&mint("repo-probe", 3), &second, &pair));
    // Diff `probe:`: `.2` (and any explicit ordinal) names the whole
    // shared-base set, never just the inventory-rank-2 seam.
    for ordinal in [2, 3, 999] {
        let diff_resolved: Vec<&ClassifiedSeam> = pair
            .iter()
            .filter(|entry| probe_id_names_seam(&mint("probe", ordinal), entry, &pair))
            .collect();
        assert_eq!(
            diff_resolved.len(),
            2,
            "diff probe .{ordinal} must name both sharing seams (ambiguous), not rank-bind"
        );
    }
}

/// #8166 round 3 (reviewer's concrete case): three identical
/// predicates, a diff touching only occurrences 1 and 3, so the
/// second changed probe is `.2`. That `.2` must not bind occurrence
/// 2's (unchanged) seam: the diff matcher names all three sharing
/// seams so the caller refuses as ambiguous, while `repo-probe:`
/// `.2` still rank-binds to exactly occurrence 2.
#[test]
fn diff_probe_second_ordinal_does_not_bind_the_middle_of_three_seams() {
    let seams = [
        classified_gap("src/pricing.rs::pricing::discounted_total", 2, "x"),
        classified_gap("src/pricing.rs::pricing::discounted_total", 3, "x"),
        classified_gap("src/pricing.rs::pricing::discounted_total", 4, "x"),
    ];
    let mint = |prefix: &str, ordinal: u32| {
        crate::analysis::fingerprint_probe_id(
            prefix,
            &crate::analysis::sanitize_path(seams[0].seam.file()),
            "predicate",
            seams[0].seam.owner(),
            &crate::analysis::normalize_rust_expression(seams[0].seam.expression()),
            ordinal,
        )
        .0
    };
    let diff_resolved: Vec<&ClassifiedSeam> = seams
        .iter()
        .filter(|entry| probe_id_names_seam(&mint("probe", 2), entry, &seams))
        .collect();
    assert_eq!(
        diff_resolved.len(),
        3,
        "diff probe .2 must name all sharing seams (ambiguous), not bind occurrence 2"
    );
    let repo_resolved: Vec<&ClassifiedSeam> = seams
        .iter()
        .filter(|entry| probe_id_names_seam(&mint("repo-probe", 2), entry, &seams))
        .collect();
    assert_eq!(repo_resolved.len(), 1);
    assert_eq!(repo_resolved[0].seam.id(), seams[1].seam.id());
}

#[test]
fn strongly_gripped_seams_do_not_get_canonical_gap_identities() {
    let mut entry = classified_gap("pricing::discounted_total", 88, "amount == threshold");
    entry.class = SeamGripClass::StronglyGripped;
    assert!(canonical_gap_identity(&entry).is_none());
    assert!(canonical_gap_identities(&[entry]).is_empty());
}

fn error_return_seam(kind: SeamKind, line: usize, expression: &str) -> ClassifiedSeam {
    let mut entry =
        classified_gap_with_expression("src/pricing.rs::pricing::parse", line, expression, "x");
    let required = match kind {
        SeamKind::ErrorVariant => RequiredDiscriminator::ErrorVariant {
            variant: "E::Empty".to_string(),
        },
        _ => RequiredDiscriminator::ReturnValue {
            description: expression.to_string(),
        },
    };
    entry.seam = RepoSeam::new(
        "src/pricing.rs",
        "src/pricing.rs::pricing::parse",
        kind,
        line * 10,
        line,
        expression,
        required,
        ExpectedSink::ReturnValue,
    );
    entry.evidence.seam_id = entry.seam.id().clone();
    entry
}

fn error_path_id(prefix: &str, entry: &ClassifiedSeam, expression: &str) -> String {
    crate::analysis::fingerprint_probe_id(
        prefix,
        &crate::analysis::sanitize_path(entry.seam.file()),
        "error_path",
        entry.seam.owner(),
        &crate::analysis::normalize_rust_expression(expression),
        1,
    )
    .0
}

/// #20497: `ripr check` mints the error-path probe on `return Err(..)` from
/// the statement; the `error_variant` seam holds only the operand.
#[test]
fn error_path_probe_on_a_return_statement_names_its_error_variant_seam() {
    let variant = error_return_seam(SeamKind::ErrorVariant, 16, "Err(E::Empty)");
    let statement = error_return_seam(SeamKind::ReturnValue, 16, "return Err(E::Empty)");
    let seams = [statement.clone(), variant.clone()];
    let printed = error_path_id("probe", &variant, "return Err(E::Empty)");
    let operand_form = error_path_id("probe", &variant, "Err(E::Empty)");
    assert_ne!(printed, operand_form);

    assert!(probe_id_names_seam(&printed, &variant, &seams));
    assert!(!probe_id_names_seam(&printed, &statement, &seams));
    // Check prints the operand form when the `return` sits in a closure, and
    // the inventory does not say whether this one does.
    assert!(probe_id_names_seam(&operand_form, &variant, &seams));
    assert!(!probe_id_names_seam(&operand_form, &statement, &seams));

    // Without the statement sibling on its line (a tail `Err(..)`), the
    // seam's own text stands, as before.
    for siblings in [
        vec![variant.clone()],
        vec![
            error_return_seam(SeamKind::ReturnValue, 17, "return Err(E::Empty)"),
            variant.clone(),
        ],
        vec![
            error_return_seam(SeamKind::ReturnValue, 16, "return Err(E::Odd)"),
            variant.clone(),
        ],
    ] {
        assert!(probe_id_names_seam(&operand_form, &variant, &siblings));
        assert!(!probe_id_names_seam(&printed, &variant, &siblings));
    }

    // The repo producer mints from the seam itself: unchanged.
    let repo_operand = error_path_id("repo-probe", &variant, "Err(E::Empty)");
    let repo_statement = error_path_id("repo-probe", &variant, "return Err(E::Empty)");
    assert!(probe_id_names_seam(&repo_operand, &variant, &seams));
    assert!(!probe_id_names_seam(&repo_statement, &variant, &seams));
}

/// Beside a tail `Err(..)` of the same variant, the statement ID names the
/// returned seam alone. The operand ID is what check prints for the tail and
/// for a `return` inside a closure, so it names both and the caller refuses it
/// as ambiguous: picking the tail could start work on a line nobody changed.
#[test]
fn an_operand_id_shared_by_a_return_and_a_tail_stays_ambiguous() {
    let returned = error_return_seam(SeamKind::ErrorVariant, 16, "Err(E::Empty)");
    let statement = error_return_seam(SeamKind::ReturnValue, 16, "return Err(E::Empty)");
    let tail = error_return_seam(SeamKind::ErrorVariant, 20, "Err(E::Empty)");
    let seams = [statement, returned.clone(), tail.clone()];
    let printed_return = error_path_id("probe", &returned, "return Err(E::Empty)");
    let printed_tail = error_path_id("probe", &tail, "Err(E::Empty)");
    let named = |id: &str| -> Vec<usize> {
        seams
            .iter()
            .filter(|entry| probe_id_names_seam(id, entry, &seams))
            .map(|entry| entry.seam.display_line())
            .collect()
    };
    assert_eq!(named(&printed_return), vec![16]);
    assert_eq!(named(&printed_tail), vec![16, 20]);
}

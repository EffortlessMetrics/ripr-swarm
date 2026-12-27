//! The category and repair route of a stage static limitation. Each test
//! holds one condition of the choice apart from the others, so a route cannot
//! be offered for a limitation that does not support it.

use super::{sample_call_presence_classified, sample_classified, stage};
use crate::analysis::ClassifiedSeam;
use crate::analysis::seams::{
    ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
};
use crate::analysis::test_grip_evidence::RelationReason;
use crate::domain::{StageState, StaticLimitKind};
use crate::output::evidence_record::{
    EvidenceRecordStaticLimitation, StageLimitationCategory, UntypedStageLimitation,
    actionability_for, evidence_record_for, is_static_limited, legacy_static_limitation_category,
    public_repair_start_spelling, push_stage_limitation, static_limitation_repair_route,
    static_limitation_repair_route_for_entry, static_limitations_for, token_has_member_access,
};

const NO_OWNER_CALL: &str =
    "No direct owner call observed for value-insensitive seam `return false`";

fn unknown_activation(summary: &str) -> ClassifiedSeam {
    let mut entry = sample_classified(StageState::Unknown, SeamGripClass::ActivationUnknown);
    entry.evidence.activate = stage(StageState::Unknown, summary);
    entry
}

/// `entry` with one related test for each of `reasons`, in order.
fn related_by(mut entry: ClassifiedSeam, reasons: &[RelationReason]) -> ClassifiedSeam {
    let Some(model) = entry.evidence.related_tests.first().cloned() else {
        return entry;
    };
    entry.evidence.related_tests = reasons
        .iter()
        .map(|reason| {
            let mut test = (*model).clone();
            test.relation_reason = *reason;
            std::sync::Arc::new(test)
        })
        .collect();
    entry
}

fn with_seam(mut entry: ClassifiedSeam, kind: SeamKind, expression: &str) -> ClassifiedSeam {
    entry.seam = RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        kind,
        42,
        88,
        expression,
        RequiredDiscriminator::CallSite {
            target: expression.to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    entry
}

/// The limitation row of `name`, whose evidence is that stage of `entry`.
fn row(entry: &ClassifiedSeam, name: &str) -> Option<EvidenceRecordStaticLimitation> {
    let evidence = match name {
        "reach" => &entry.evidence.reach,
        "activate" => &entry.evidence.activate,
        _ => &entry.evidence.discriminate,
    };
    let mut rows = Vec::new();
    push_stage_limitation(&mut rows, name, evidence, entry);
    rows.pop()
}

fn category(entry: &ClassifiedSeam, name: &str) -> Option<String> {
    row(entry, name).map(|row| row.category)
}

#[test]
fn each_reason_wording_names_its_category_alone() {
    for (stage, state, reason, expected) in [
        (
            "activate",
            "unknown",
            "rust_call_fact_budget: a macro",
            "rust_call_fact_budget",
        ),
        (
            "activate",
            "unknown",
            "a cross-file value",
            "cross_file_constant_unresolved",
        ),
        (
            "activate",
            "unknown",
            "a cross file value",
            "cross_file_constant_unresolved",
        ),
        (
            "activate",
            "unknown",
            "an unresolved constant",
            "cross_file_constant_unresolved",
        ),
        (
            "activate",
            "unknown",
            "a constant boundary",
            "cross_file_constant_unresolved",
        ),
        ("activate", "unknown", "a macro", "macro_generated_value"),
        (
            "activate",
            "unknown",
            "a generated name",
            "macro_generated_value",
        ),
        (
            "observe",
            "unknown",
            "an opaque helper",
            "opaque_helper_call",
        ),
        (
            "observe",
            "unknown",
            "an opaque fixture",
            "opaque_helper_call",
        ),
        (
            "propagate",
            "unknown",
            "dynamic dispatch",
            "dynamic_dispatch",
        ),
        (
            "propagate",
            "unknown",
            "opaque dispatch",
            "dynamic_dispatch",
        ),
        (
            "propagate",
            "unknown",
            "a side effect",
            "side_effect_sink_unknown",
        ),
        (
            "propagate",
            "unknown",
            "a side-effect",
            "side_effect_sink_unknown",
        ),
        (
            "propagate",
            "unknown",
            "an effect sink",
            "side_effect_sink_unknown",
        ),
        (
            "activate",
            "unknown",
            "No literal activation values",
            "activation_value_unresolved",
        ),
        // The last stage names a limitation by itself, and so does the state.
        (
            "classification",
            "unknown",
            "no wording",
            "opaque_static_evidence",
        ),
        ("reach", "opaque", "no wording", "opaque_static_evidence"),
        (
            "reach",
            "unknown",
            "no wording",
            "reachability_static_unknown",
        ),
    ] {
        assert_eq!(
            legacy_static_limitation_category(stage, state, reason).as_str(),
            expected,
            "{stage}/{state}: {reason}"
        );
    }
}

#[test]
fn a_specialised_route_is_offered_only_for_its_own_category() {
    use RelationReason as R;
    use UntypedStageLimitation as U;
    let absent = "activation_owner_call_absent";
    let boundary = StaticLimitKind::ActivationBoundaryInputUnresolved.as_str();
    let operand = |form: &str| {
        unknown_activation(&format!(
            "{boundary}: Boundary activation operand is {form}"
        ))
    };
    // Every seam here has a more specific route under one category.
    let entries = [
        with_seam(
            related_by(unknown_activation(NO_OWNER_CALL), &[R::SameTestFile]),
            SeamKind::CallPresence,
            "description.clone()",
        ),
        with_seam(
            related_by(
                unknown_activation(NO_OWNER_CALL),
                &[R::AssertionTargetAffinity],
            ),
            SeamKind::ReturnValue,
            "false",
        ),
        sample_call_presence_classified(),
        related_by(
            unknown_activation(NO_OWNER_CALL),
            &[R::FixtureOwnerAffinity],
        ),
        operand("iterator-derived"),
        operand("closure-derived"),
        with_seam(
            operand("local or computed"),
            SeamKind::PredicateBoundary,
            "row.amount >= limit",
        ),
    ];
    for entry in &entries {
        let own = if entry.evidence.activate.summary.starts_with(boundary) {
            boundary
        } else {
            absent
        };
        for category in U::ALL
            .iter()
            .map(|category| category.as_str())
            .chain([boundary, "dynamic_dispatch", "rust_call_fact_budget"])
            .filter(|category| !category.starts_with(own))
        {
            // The owner-call routes read the related tests, whichever way the
            // boundary operand is spelled.
            if own == boundary && category.starts_with(absent) {
                continue;
            }
            assert_eq!(
                static_limitation_repair_route_for_entry(category, entry),
                static_limitation_repair_route(category),
                "{category}: {}",
                entry.evidence.activate.summary
            );
        }
    }
}

#[test]
fn a_missing_owner_call_is_named_by_how_its_tests_relate() {
    use RelationReason as R;
    for (reasons, expected) in [
        (&[][..], "activation_owner_call_absent"),
        (&[R::DirectOwnerCall][..], "activation_owner_call_absent"),
        (&[R::HelperOwnerCall][..], "activation_owner_call_absent"),
        (
            &[R::SameTestFile][..],
            "activation_owner_call_absent_same_file_only",
        ),
        (
            &[R::SameTestFile, R::FixtureOwnerAffinity][..],
            "activation_owner_call_absent_same_file_only",
        ),
        // One owner call among them is an owner call.
        (
            &[R::SameTestFile, R::DirectOwnerCall][..],
            "activation_owner_call_absent",
        ),
        (
            &[R::SameTestFile, R::HelperOwnerCall][..],
            "activation_owner_call_absent",
        ),
        (
            &[R::SameTestFile, R::AssertionTargetAffinity][..],
            "activation_owner_call_absent_assertion_target_affinity",
        ),
        // The nearest related test decides.
        (
            &[R::FixtureOwnerAffinity, R::SameTestFile][..],
            "activation_owner_call_absent_affinity_only",
        ),
    ] {
        let entry = related_by(unknown_activation(NO_OWNER_CALL), reasons);
        assert_eq!(
            category(&entry, "activate").as_deref(),
            Some(expected),
            "{reasons:?}"
        );
    }
}

#[test]
fn only_a_method_call_takes_the_receiver_method_route() {
    let method = "analysis/same-file-receiver-method-owner-call-tracing";
    let plain = "analysis/same-file-owner-call-tracing";
    for (kind, expression, expected) in [
        (SeamKind::CallPresence, "description.clone()", method),
        (SeamKind::CallPresence, "render(row.name)", plain),
        (SeamKind::CallPresence, "render(name)", plain),
        (SeamKind::ReturnValue, "description.clone()", plain),
    ] {
        let entry = with_seam(
            related_by(
                unknown_activation(NO_OWNER_CALL),
                &[RelationReason::SameTestFile],
            ),
            kind,
            expression,
        );
        assert_eq!(
            row(&entry, "activate")
                .map(|row| row.repair_route)
                .as_deref(),
            Some(expected),
            "{expression}"
        );
    }
}

#[test]
fn a_member_operand_is_one_whole_dotted_name() {
    for token in [
        "_row.field",
        "_.field",
        "row._field",
        "row2.field_1",
        "row.a.b",
        "-row.x",
    ] {
        assert!(token_has_member_access(token), "{token}");
    }
    for token in [
        "row.", "row.a-b", "row.1", "2row.a",
        // Half of a parenthesised operand, or of a call.
        "(row.ab", "ab.cd)", "((row.a)", "(row.a))", "f(row.a",
    ] {
        assert!(!token_has_member_access(token), "{token}");
    }
}

#[test]
fn a_macro_limit_belongs_to_the_stage_that_names_it() {
    let macro_reach = StaticLimitKind::RustMacroReachUnresolved;
    // Reach names the macro, so reach is opaque evidence.
    let mut entry = unknown_activation(NO_OWNER_CALL);
    entry.evidence.reach = stage(StageState::Unknown, "a macro hides the call");
    entry.evidence.unresolved_reach_limit = Some(macro_reach);
    assert_eq!(
        category(&entry, "reach").as_deref(),
        Some("opaque_static_evidence")
    );
    // The activation row keeps what its own stage says.
    assert_eq!(
        category(&entry, "activate").as_deref(),
        Some("activation_owner_call_absent")
    );
    assert_eq!(
        StageLimitationCategory::from_kind("activate", macro_reach).as_str(),
        macro_reach.as_str()
    );
}

#[test]
fn an_unresolved_outcome_is_named_in_the_limit_and_in_the_reason() {
    for (limit, reason) in [
        (
            StaticLimitKind::RustPanicOutcomeUnresolved,
            "the changed code's role in the expected panic is unresolved",
        ),
        (
            StaticLimitKind::RustFrameworkOracleUnresolved,
            "whether the framework oracle notices the changed field is unresolved",
        ),
    ] {
        let mut entry = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
        entry.evidence.discriminate = stage(
            StageState::Weak,
            &format!("{}: not settled", limit.as_str()),
        );
        assert_eq!(
            category(&entry, "discriminate").as_deref(),
            Some(limit.as_str())
        );
        assert_eq!(actionability_for(&entry, &[]).reason, reason);

        // A name that only begins like the limit is not that limit.
        entry.evidence.discriminate = stage(
            StageState::Weak,
            &format!("{}_flag is read", limit.as_str()),
        );
        assert!(!is_static_limited(&entry), "{}", limit.as_str());
    }
    // Any other limit keeps the general reason.
    let entry = unknown_activation(NO_OWNER_CALL);
    assert_eq!(
        actionability_for(&entry, &[]).reason,
        "static evidence is opaque or unknown for this seam"
    );
}

#[test]
fn an_activation_that_no_test_reaches_is_not_a_limit_by_itself() {
    for summary in [
        "No concrete activation values observed for seam `x`",
        NO_OWNER_CALL,
    ] {
        let mut entry = unknown_activation(summary);
        entry.class = SeamGripClass::Ungripped;
        entry.evidence.reach = stage(StageState::No, "no static test path");
        assert!(!is_static_limited(&entry), "{summary}");
        assert!(
            static_limitations_for(&entry)
                .iter()
                .all(|row| row.stage != "activate"),
            "{summary}"
        );
        // Another unknown stage still is.
        entry.evidence.propagate = stage(StageState::Unknown, "the sink is not known");
        assert!(is_static_limited(&entry), "{summary}");
    }
}

#[test]
fn a_seam_with_no_value_to_find_is_not_missing_one() {
    let mut entry = sample_call_presence_classified();
    entry.class = SeamGripClass::WeaklyGripped;
    entry.evidence.activate = stage(StageState::Yes, "the call runs");
    let rows = static_limitations_for(&entry);
    let rows = rows
        .iter()
        .map(|row| (row.category.as_str(), row.repair_route.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [(
            crate::output::evidence_record::REPAIR_ROUTE_EVIDENCE_CATEGORY,
            crate::output::evidence_record::REPAIR_ROUTE_EVIDENCE_REPAIR_ROUTE,
        )]
    );
    // Its record offers no repair either.
    assert_eq!(
        evidence_record_for(&entry, None).actionability.class,
        "static_limitation"
    );
}

#[test]
fn a_repair_start_needs_a_seam_and_keeps_an_underscore() {
    let start = |seam: &str| {
        public_repair_start_spelling(&format!(
            "ripr agent repair --root . --seam-id {seam} --phase before"
        ))
    };
    assert_eq!(
        start("seam_b").as_deref(),
        Some("ripr repair seam_b --root .")
    );
    assert_eq!(start(""), None);
}

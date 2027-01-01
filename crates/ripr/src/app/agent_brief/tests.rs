#![cfg(not(ripr_lib_test_skip = "app"))]
use super::*;
use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
use crate::analysis::test_grip_evidence::{
    RelatedTestGrip, RelationConfidence, RelationReason, TestGripEvidence,
};
use crate::config::{RiprConfig, tests_only_parse};
use crate::domain::{
    Confidence, DiscriminatorShape, MissingDiscriminatorFact, OracleKind, OracleStrength,
    StageEvidence, StageState,
};
use std::collections::BTreeMap;

fn stage(state: StageState) -> StageEvidence {
    StageEvidence::new(state, Confidence::Medium, "test stage")
}

pub(super) fn classified(
    file: &str,
    line: usize,
    owner: &str,
    expression: &str,
    class: SeamGripClass,
) -> ClassifiedSeam {
    let seam = RepoSeam::new(
        file,
        owner,
        SeamKind::PredicateBoundary,
        line * 10,
        line,
        expression,
        RequiredDiscriminator::BoundaryValue {
            description: expression.to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let seam_id = seam.id().clone();
    ClassifiedSeam {
        seam,
        class,
        evidence: TestGripEvidence {
            seam_id,
            related_tests: vec![Arc::new(RelatedTestGrip {
                assertion_targets_non_function: None,
                test_name: format!("{owner}_test"),
                file: PathBuf::from("tests/sample.rs"),
                line: 5,
                test_target: Some(
                    crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
                        &format!("{owner}_test"),
                        std::path::Path::new("tests/sample.rs"),
                        5,
                    ),
                ),
                oracle_kind: OracleKind::ExactValue,
                oracle_strength: OracleStrength::Strong,
                evidence_summary: "exact value assertion".to_string(),
                relation_reason: RelationReason::DirectOwnerCall,
                relation_confidence: RelationConfidence::High,
            })],
            reach: stage(StageState::Yes),
            unresolved_reach_limit: None,
            activate: stage(StageState::Yes),
            propagate: stage(StageState::Yes),
            observe: stage(StageState::Yes),
            discriminate: stage(StageState::Weak),
            observed_values: Vec::new(),
            missing_discriminators: vec![MissingDiscriminatorFact {
                value: "boundary value".to_string(),
                reason: "missing equality boundary".to_string(),
                flow_sink: None,
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }],
            new_test_target: None,
            statically_contradicted_related_tests: 0,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
    }
}

#[test]
fn same_line_error_variant_seam_leads_its_return_value_twin() -> Result<(), String> {
    // #14702: one changed `return Err(..)` line yields both seam kinds.
    // Before the tie-break the seam-id hash ordered them, so the
    // unresolved return-value seam could lead the brief.
    let with_kind = |kind: SeamKind, expression: &str| {
        let mut entry = classified(
            "src/lib.rs",
            12,
            "names::parse_name",
            expression,
            SeamGripClass::WeaklyGripped,
        );
        entry.seam = RepoSeam::new(
            "src/lib.rs",
            "names::parse_name",
            kind,
            120,
            12,
            expression,
            RequiredDiscriminator::BoundaryValue {
                description: expression.to_string(),
            },
            ExpectedSink::ReturnValue,
        );
        entry
    };
    let error_variant = with_kind(SeamKind::ErrorVariant, "Err(NameError::Empty)");
    let return_value = with_kind(SeamKind::ReturnValue, "return Err(NameError::Empty)");
    let why_now = AgentBriefWhyNow {
        reason: AgentBriefWhyNowReason::ChangedLineIntersectsSeam,
        confidence: AgentBriefWhyNowConfidence::High,
        evidence: "changed line 12 intersects the seam origin".to_string(),
    };
    let config = RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    for (left, right, expected) in [
        (&error_variant, &return_value, Ordering::Less),
        (&return_value, &error_variant, Ordering::Greater),
    ] {
        let order = compare_selected_parts(left, &why_now, right, &why_now, policy);
        if order != expected {
            return Err(format!(
                "error_variant must lead return_value on the same line: {} vs {} gave {order:?}",
                left.seam.id().as_str(),
                right.seam.id().as_str()
            ));
        }
    }
    Ok(())
}

fn twin_seam(
    line: usize,
    kind: SeamKind,
    expression: &str,
    class: SeamGripClass,
) -> ClassifiedSeam {
    owned_twin_seam("names::parse_name", line, kind, expression, class)
}

fn owned_twin_seam(
    owner: &str,
    line: usize,
    kind: SeamKind,
    expression: &str,
    class: SeamGripClass,
) -> ClassifiedSeam {
    let mut entry = classified("src/lib.rs", line, owner, expression, class);
    entry.seam = RepoSeam::new(
        "src/lib.rs",
        owner,
        kind,
        line * 10,
        line,
        expression,
        RequiredDiscriminator::BoundaryValue {
            description: expression.to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    entry
}

fn permutations(len: usize) -> Vec<Vec<usize>> {
    if len == 0 {
        return vec![Vec::new()];
    }
    let mut all = Vec::new();
    for rest in permutations(len - 1) {
        for at in 0..=rest.len() {
            let mut order = rest.clone();
            order.insert(at, len - 1);
            all.push(order);
        }
    }
    all
}

#[test]
fn complete_brief_folds_return_value_twin_into_same_line_error_variant() -> Result<(), String> {
    // #14702: the error_variant scenario's shape. Two changed `return
    // Err(..)` lines each yield both seam kinds; the twins must not spend
    // the cap of 3 and push the other changed seam out.
    let entries = vec![
        twin_seam(
            12,
            SeamKind::ReturnValue,
            "return Err(NameError::Empty)",
            SeamGripClass::WeaklyGripped,
        ),
        twin_seam(
            12,
            SeamKind::ErrorVariant,
            "Err(NameError::Empty)",
            SeamGripClass::WeaklyGripped,
        ),
        twin_seam(
            9,
            SeamKind::ReturnValue,
            "return Err(NameError::Empty);",
            SeamGripClass::WeaklyGripped,
        ),
        twin_seam(
            9,
            SeamKind::ErrorVariant,
            "Err(NameError::Empty)",
            SeamGripClass::WeaklyGripped,
        ),
        // Not a twin: a different expression on the same line stays.
        twin_seam(
            9,
            SeamKind::ReturnValue,
            "return Err(NameError::TooLong)",
            SeamGripClass::WeaklyGripped,
        ),
    ];
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/lib.rs")]);
    let selected = select(&entries, &working_set, 3);
    let shown = selected
        .top_seams
        .iter()
        .map(|entry| (entry.seam.seam.kind(), entry.seam.seam.display_line()))
        .collect::<Vec<_>>();
    if shown
        != [
            (SeamKind::ErrorVariant, 9),
            (SeamKind::ReturnValue, 9),
            (SeamKind::ErrorVariant, 12),
        ]
    {
        return Err(format!("folded brief shows {shown:?}"));
    }
    let kept_other = selected
        .top_seams
        .iter()
        .any(|entry| entry.seam.seam.expression() == "return Err(NameError::TooLong)");
    if !kept_other || selected.omitted_by_cap != 0 {
        return Err(format!(
            "a non-twin seam must stay visible and folds must not count as capped: {:?}",
            selected.warnings
        ));
    }
    if !selected.warnings.iter().any(|warning| {
        warning == "2 return_value seams were folded into the error_variant seam on the same line"
    }) {
        return Err(format!("missing fold warning: {:?}", selected.warnings));
    }
    Ok(())
}

#[test]
fn return_value_twin_folds_only_into_an_error_variant_of_the_same_owner() -> Result<(), String> {
    // Two one-line functions on the same source line can share the
    // `Err(..)` text; a seam of one owner must not fold into the other's.
    let entries = vec![
        owned_twin_seam(
            "names::parse_name",
            7,
            SeamKind::ReturnValue,
            "return Err(NameError::Empty)",
            SeamGripClass::WeaklyGripped,
        ),
        owned_twin_seam(
            "names::parse_alias",
            7,
            SeamKind::ErrorVariant,
            "Err(NameError::Empty)",
            SeamGripClass::WeaklyGripped,
        ),
        owned_twin_seam(
            "names::parse_alias",
            7,
            SeamKind::ReturnValue,
            "return Err(NameError::Empty)",
            SeamGripClass::WeaklyGripped,
        ),
    ];
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/lib.rs")]);
    let selected = select(&entries, &working_set, 3);
    let shown = selected
        .top_seams
        .iter()
        .map(|entry| (entry.seam.seam.owner(), entry.seam.seam.kind()))
        .collect::<Vec<_>>();
    if shown.len() != 2
        || !shown.contains(&("names::parse_name", SeamKind::ReturnValue))
        || !shown.contains(&("names::parse_alias", SeamKind::ErrorVariant))
    {
        return Err(format!("owner-scoped fold shows {shown:?}"));
    }
    if !selected.warnings.iter().any(|warning| {
        warning == "1 return_value seam was folded into the error_variant seam on the same line"
    }) {
        return Err(format!(
            "missing singular fold warning: {:?}",
            selected.warnings
        ));
    }
    Ok(())
}

#[test]
fn streamed_brief_folds_twins_like_complete_brief_in_every_arrival_order() -> Result<(), String> {
    // #14702: the streamed path must match the complete path whichever
    // twin arrives first, including when the return-value twin ranks
    // above the cap and its error-variant twin ranks below another seam:
    // the seam between them must survive retention.
    use crate::analysis::ScopedEvidenceConsumer;
    let config = RiprConfig::default();
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/lib.rs")]);
    let entries = vec![
        twin_seam(
            12,
            SeamKind::ReturnValue,
            "return Err(NameError::Empty)",
            SeamGripClass::WeaklyGripped,
        ),
        classified(
            "src/lib.rs",
            5,
            "names::parse_name",
            "len > 10",
            SeamGripClass::Ungripped,
        ),
        twin_seam(
            12,
            SeamKind::ErrorVariant,
            "Err(NameError::Empty)",
            SeamGripClass::ReachableUnrevealed,
        ),
        twin_seam(
            20,
            SeamKind::ReturnValue,
            "return Err(NameError::Lone)",
            SeamGripClass::ReachableUnrevealed,
        ),
    ];
    for limit in [1, 2, 3, 10] {
        let expected = select(&entries, &working_set, limit);
        if limit == 1 && selected_ids(&expected) != [entries[1].seam.id().as_str().to_string()] {
            return Err(format!(
                "complete brief at cap 1 shows {:?}",
                selected_ids(&expected)
            ));
        }
        for order in permutations(entries.len()) {
            let mut actual = BoundedAgentBrief::new(
                &working_set,
                limit,
                AgentBriefPolicy::from_config(&config),
            )?;
            for &ordinal in &order {
                actual.observe(ordinal, entries[ordinal].clone())?;
                if actual.retained_payloads() > 2 * limit {
                    return Err(format!(
                        "cap {limit} retained {}",
                        actual.retained_payloads()
                    ));
                }
            }
            let selected = actual.selection()?;
            if selected_ids(&selected) != selected_ids(&expected)
                || selected.warnings != expected.warnings
                || selected.omitted_by_cap != expected.omitted_by_cap
                || selected.returned != expected.returned
            {
                return Err(format!(
                    "cap {limit} order {order:?}: streamed {:?} {:?} vs complete {:?} {:?}",
                    selected_ids(&selected),
                    selected.warnings,
                    selected_ids(&expected),
                    expected.warnings
                ));
            }
        }
    }
    Ok(())
}

/// Seams the real producer emits for `src/lib.rs`, each wrapped as a
/// classified seam of `class`.
fn produced_seams(source: &str, class: SeamGripClass) -> Result<Vec<ClassifiedSeam>, String> {
    use crate::analysis::{RaRustSyntaxAdapter, RustIndex, RustSyntaxAdapter};
    let path = PathBuf::from("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(&path, source)?;
    let mut index = RustIndex::default();
    index.extend_functions(facts.functions.iter().cloned());
    index.insert_file_only(path.clone(), facts);
    Ok(crate::analysis::inventory_seams_from_index(&[path], &index)
        .into_iter()
        .map(|seam| {
            let mut entry = classified(
                "src/lib.rs",
                seam.display_line(),
                seam.owner(),
                seam.expression(),
                class,
            );
            entry.seam = seam;
            entry
        })
        .collect())
}

#[test]
fn producer_return_err_twins_fold_in_both_selection_paths() -> Result<(), String> {
    // #14708 review: build the twins through the producer, not by hand,
    // and check that the fold fires on the shapes it actually stores.
    let source = "pub enum NameError {\n    Empty,\n    TooLong,\n}\n\npub fn parse_name(raw: &str) -> Result<String, NameError> {\n    if raw.is_empty() {\n        return Err(NameError::Empty);\n    }\n    if raw.len() > 10 {\n        return Err(NameError::TooLong);\n    }\n    Ok(raw.to_string())\n}\n";
    let entries: Vec<ClassifiedSeam> = produced_seams(source, SeamGripClass::WeaklyGripped)?
        .into_iter()
        .filter(|entry| {
            matches!(
                entry.seam.kind(),
                SeamKind::ReturnValue | SeamKind::ErrorVariant
            ) && matches!(entry.seam.display_line(), 8 | 11)
        })
        .collect();
    // Fixture check: both kinds on both lines. The producer stores the
    // return_value seam as the `return Err(..)` statement and the
    // error_variant seam as its bare `Err(..)` constructor.
    for line in [8, 11] {
        for (kind, prefix) in [
            (SeamKind::ReturnValue, "return Err(NameError::"),
            (SeamKind::ErrorVariant, "Err(NameError::"),
        ] {
            let seam = entries
                .iter()
                .find(|entry| entry.seam.kind() == kind && entry.seam.display_line() == line)
                .ok_or_else(|| format!("producer emitted no {kind:?} seam on line {line}"))?;
            if !seam.seam.expression().starts_with(prefix) {
                return Err(format!(
                    "unexpected producer expression {:?} for {kind:?}",
                    seam.seam.expression()
                ));
            }
        }
    }
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/lib.rs")]);
    let complete = select(&entries, &working_set, 3);
    let shown = complete
        .top_seams
        .iter()
        .map(|entry| (entry.seam.seam.kind(), entry.seam.seam.display_line()))
        .collect::<Vec<_>>();
    if shown != [(SeamKind::ErrorVariant, 8), (SeamKind::ErrorVariant, 11)]
        || complete.omitted_by_cap != 0
    {
        return Err(format!(
            "producer twins did not fold: {shown:?} omitted {}",
            complete.omitted_by_cap
        ));
    }
    if !complete.warnings.iter().any(|warning| {
        warning == "2 return_value seams were folded into the error_variant seam on the same line"
    }) {
        return Err(format!("missing fold warning: {:?}", complete.warnings));
    }
    let config = RiprConfig::default();
    for limit in [1, 2, 3] {
        let expected = select(&entries, &working_set, limit);
        for order in permutations(entries.len()) {
            let mut streamed = BoundedAgentBrief::new(
                &working_set,
                limit,
                AgentBriefPolicy::from_config(&config),
            )?;
            for &ordinal in &order {
                streamed.observe(ordinal, entries[ordinal].clone())?;
            }
            let selected = streamed.selection()?;
            if selected_ids(&selected) != selected_ids(&expected)
                || selected.warnings != expected.warnings
                || selected.omitted_by_cap != expected.omitted_by_cap
            {
                return Err(format!(
                    "cap {limit} order {order:?}: streamed {:?} {:?} vs complete {:?} {:?}",
                    selected_ids(&selected),
                    selected.warnings,
                    selected_ids(&expected),
                    expected.warnings
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn streamed_brief_bounds_twin_retention_and_says_when_it_overflowed() -> Result<(), String> {
    // #14702 review: unmatched return-value twins must not grow payload
    // retention without bound. Past twice the cap the streamed selection
    // drops seams and must say a lower-ranked seam may be missing.
    use crate::analysis::ScopedEvidenceConsumer;
    let config = RiprConfig::default();
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/lib.rs")]);
    let mut entries = (0..3)
        .map(|i| {
            twin_seam(
                10 + i,
                SeamKind::ReturnValue,
                &format!("return Err(NameError::Case{i})"),
                SeamGripClass::WeaklyGripped,
            )
        })
        .collect::<Vec<_>>();
    entries.push(classified(
        "src/lib.rs",
        5,
        "names::parse_name",
        "len > 10",
        SeamGripClass::Ungripped,
    ));
    entries.extend((0..3).map(|i| {
        twin_seam(
            10 + i,
            SeamKind::ErrorVariant,
            &format!("Err(NameError::Case{i})"),
            SeamGripClass::ReachableUnrevealed,
        )
    }));
    let overflow_warning = "streamed selection dropped seams past its retention bound before \
             return_value twins folded; lower-ranked visible seams may be missing from this brief";
    let expected = select(&entries, &working_set, 1);
    let mut actual =
        BoundedAgentBrief::new(&working_set, 1, AgentBriefPolicy::from_config(&config))?;
    for (ordinal, entry) in entries.iter().enumerate() {
        actual.observe(ordinal, entry.clone())?;
        if actual.retained_payloads() > 2 {
            return Err(format!(
                "retained {} payloads at cap 1",
                actual.retained_payloads()
            ));
        }
    }
    let selected = actual.selection()?;
    if selected_ids(&expected) != [entries[3].seam.id().as_str().to_string()]
        || selected_ids(&selected) == selected_ids(&expected)
        || !selected
            .warnings
            .iter()
            .any(|warning| warning == overflow_warning)
        || expected
            .warnings
            .iter()
            .any(|warning| warning == overflow_warning)
    {
        return Err(format!(
            "streamed {:?} {:?} vs complete {:?} {:?}",
            selected_ids(&selected),
            selected.warnings,
            selected_ids(&expected),
            expected.warnings
        ));
    }
    Ok(())
}

#[test]
fn streamed_selection_matches_complete_ranking_and_omissions_across_windows() -> Result<(), String>
{
    use crate::analysis::ScopedEvidenceConsumer;
    let config = RiprConfig::default();
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/pricing.rs")]);
    let entries = (0..97)
        .map(|i| {
            classified(
                "src/pricing.rs",
                i + 1,
                &format!("pricing::case_{i}"),
                "value > 10",
                match i % 7 {
                    0 => SeamGripClass::WeaklyGripped,
                    1 => SeamGripClass::Ungripped,
                    2 => SeamGripClass::ActivationUnknown,
                    3 => SeamGripClass::StronglyGripped,
                    4 => SeamGripClass::Intentional,
                    5 => SeamGripClass::Suppressed,
                    _ => SeamGripClass::ReachableUnrevealed,
                },
            )
        })
        .collect::<Vec<_>>();
    let expected = select(&entries, &working_set, 10);
    for width in [1, 7, 32, 33] {
        let mut actual =
            BoundedAgentBrief::new(&working_set, 10, AgentBriefPolicy::from_config(&config))?;
        // First-stage ordering need not match inventory ordering.
        let order = (0..entries.len()).rev().collect::<Vec<_>>();
        for window in order.chunks(width) {
            for &ordinal in window {
                actual.observe(ordinal, entries[ordinal].clone())?;
                assert!(actual.retained_payloads() <= 10);
            }
        }
        let selected = actual.selection()?;
        assert_eq!(selected_ids(&selected), selected_ids(&expected));
        assert_eq!(selected.warnings, expected.warnings);
        assert_eq!(
            selected
                .top_seams
                .iter()
                .map(|s| &s.why_now)
                .collect::<Vec<_>>(),
            expected
                .top_seams
                .iter()
                .map(|s| &s.why_now)
                .collect::<Vec<_>>()
        );
    }
    Ok(())
}

#[test]
fn streamed_first_stage_threshold_matches_full_selection_with_hidden_ties() -> Result<(), String> {
    use crate::analysis::ScopedEvidenceConsumer;
    let config = RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let working_set = AgentBriefResolvedWorkingSet::base(
        "main",
        (1..=24)
            .map(|line| AgentBriefLine::new("src/pricing.rs", line))
            .collect(),
    );
    let scope = AgentBriefChangedScope::new(&working_set);
    for visible in [9, 10, 11] {
        let entries = (1..=24)
            .map(|line| {
                classified(
                    "src/pricing.rs",
                    line,
                    "pricing::same_owner",
                    "n > 10",
                    if line <= visible {
                        SeamGripClass::WeaklyGripped
                    } else {
                        SeamGripClass::StronglyGripped
                    },
                )
            })
            .collect::<Vec<_>>();
        let expected = scope.fills_selection(&entries, 10, policy);
        assert_eq!(expected, visible >= 10);
        let mut sink = BoundedAgentBrief::new(&working_set, 10, policy)?;
        for (ordinal, entry) in entries.iter().enumerate().rev() {
            sink.observe(ordinal, entry.clone())?;
        }
        assert_eq!(sink.first_stage_sufficient(), expected);
        assert_eq!(
            selected_ids(&sink.selection()?),
            selected_ids(&select(&entries, &working_set, 10))
        );
    }
    Ok(())
}

#[test]
fn streamed_selection_rejects_duplicate_identity_across_windows() -> Result<(), String> {
    let config = RiprConfig::default();
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/pricing.rs")]);
    let entry = classified(
        "src/pricing.rs",
        1,
        "pricing::a",
        "value > 10",
        SeamGripClass::WeaklyGripped,
    );
    let mut actual =
        BoundedAgentBrief::new(&working_set, 10, AgentBriefPolicy::from_config(&config))?;
    actual.observe(0, entry.clone())?;
    assert_eq!(
        actual.observe(32, entry).err().as_deref(),
        Some("duplicate seam identity in streamed review evidence")
    );
    Ok(())
}

fn related_test(
    entry: &mut ClassifiedSeam,
    file: &str,
    line: usize,
    confidence: RelationConfidence,
) {
    Arc::make_mut(&mut entry.evidence.related_tests[0]).file = PathBuf::from(file);
    Arc::make_mut(&mut entry.evidence.related_tests[0]).line = line;
    Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_confidence = confidence;
}

fn selected_ids(selection: &AgentBriefSelection<'_>) -> Vec<String> {
    selection
        .top_seams
        .iter()
        .map(|entry| entry.seam.seam.id().as_str().to_string())
        .collect()
}

fn select<'a>(
    seams: &'a [ClassifiedSeam],
    working_set: &AgentBriefResolvedWorkingSet,
    requested_max: usize,
) -> AgentBriefSelection<'a> {
    let config = RiprConfig::default();
    select_agent_brief_seams(
        seams,
        working_set,
        requested_max,
        AgentBriefPolicy::from_config(&config),
    )
}

fn select_with_config<'a>(
    seams: &'a [ClassifiedSeam],
    working_set: &AgentBriefResolvedWorkingSet,
    requested_max: usize,
    config: &RiprConfig,
) -> AgentBriefSelection<'a> {
    select_agent_brief_seams(
        seams,
        working_set,
        requested_max,
        AgentBriefPolicy::from_config(config),
    )
}

#[test]
fn agent_brief_why_now_vocabulary_matches_spec_contract() {
    assert_eq!(AgentBriefWorkingSetSource::Diff.as_str(), "diff");
    assert_eq!(AgentBriefWorkingSetSource::Base.as_str(), "base");
    assert_eq!(AgentBriefWorkingSetSource::Files.as_str(), "files");
    assert_eq!(AgentBriefWorkingSetSource::SeamId.as_str(), "seam_id");

    assert_eq!(
        AGENT_BRIEF_WHY_NOW_REASON_VOCABULARY.map(AgentBriefWhyNowReason::as_str),
        [
            "changed_line_intersects_seam",
            "changed_owner_function",
            "changed_test_for_related_seam",
            "changed_assertion_near_related_test",
            "same_file_seam",
            "explicit_seam_id",
            "repo_actionable_fallback",
        ]
    );
    let priority_cases = [
        (
            AgentBriefWhyNowReason::ChangedLineIntersectsSeam,
            AgentBriefWhyNowConfidence::High,
            1,
        ),
        (
            AgentBriefWhyNowReason::ChangedOwnerFunction,
            AgentBriefWhyNowConfidence::High,
            2,
        ),
        (
            AgentBriefWhyNowReason::ChangedTestForRelatedSeam,
            AgentBriefWhyNowConfidence::High,
            3,
        ),
        (
            AgentBriefWhyNowReason::ChangedAssertionNearRelatedTest,
            AgentBriefWhyNowConfidence::Medium,
            4,
        ),
        (
            AgentBriefWhyNowReason::ChangedTestForRelatedSeam,
            AgentBriefWhyNowConfidence::Medium,
            5,
        ),
        (
            AgentBriefWhyNowReason::SameFileSeam,
            AgentBriefWhyNowConfidence::Medium,
            6,
        ),
        (
            AgentBriefWhyNowReason::ExplicitSeamId,
            AgentBriefWhyNowConfidence::High,
            0,
        ),
        (
            AgentBriefWhyNowReason::RepoActionableFallback,
            AgentBriefWhyNowConfidence::Low,
            7,
        ),
    ];
    for (reason, confidence, expected) in priority_cases {
        assert_eq!(
            why_now_sort_priority(&AgentBriefWhyNow {
                reason,
                confidence,
                evidence: String::new(),
            }),
            expected
        );
    }

    assert_eq!(
        AGENT_BRIEF_WHY_NOW_CONFIDENCE_VOCABULARY.map(AgentBriefWhyNowConfidence::as_str),
        ["high", "medium", "low", "unknown"]
    );
}

#[test]
fn agent_brief_base_working_set_derives_files_from_changed_lines() {
    let working_set = AgentBriefResolvedWorkingSet::base(
        "main",
        vec![
            AgentBriefLine::new("src/pricing.rs", 88),
            AgentBriefLine::new("src/pricing.rs", 89),
            AgentBriefLine::new("src/tax.rs", 12),
        ],
    );

    assert_eq!(working_set.source, AgentBriefWorkingSetSource::Base);
    assert_eq!(working_set.base.as_deref(), Some("main"));
    assert_eq!(working_set.diff, None);
    assert_eq!(working_set.seam_id, None);
    assert_eq!(
        working_set.files,
        vec![PathBuf::from("src/pricing.rs"), PathBuf::from("src/tax.rs")]
    );
}

#[test]
fn agent_brief_selector_ranks_explicit_seam_id_first() {
    let unrelated = classified(
        "src/pricing.rs",
        12,
        "pricing::unrelated",
        "amount > 0",
        SeamGripClass::WeaklyGripped,
    );
    let requested = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::ReachableUnrevealed,
    );
    let seam_id = requested.seam.id().as_str().to_string();
    let seams = vec![unrelated, requested];

    let selection = select(&seams, &AgentBriefResolvedWorkingSet::seam_id(&seam_id), 3);

    assert_eq!(selected_ids(&selection), vec![seam_id]);
    assert_eq!(
        selection.top_seams[0].why_now.reason,
        AgentBriefWhyNowReason::ExplicitSeamId
    );
    assert_eq!(
        selection.top_seams[0].why_now.confidence,
        AgentBriefWhyNowConfidence::High
    );
    assert!(selection.warnings.is_empty());
}

#[test]
fn agent_brief_selector_prefers_changed_line_intersection_over_same_file() {
    let same_file = classified(
        "src/pricing.rs",
        12,
        "pricing::below_threshold",
        "amount < discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    let touched = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::ReachableUnrevealed,
    );
    let touched_id = touched.seam.id().as_str().to_string();
    let seams = vec![same_file, touched];
    let working_set = AgentBriefResolvedWorkingSet::diff(
        "change.diff",
        vec![AgentBriefLine::new("src/pricing.rs", 88)],
    );

    let selection = select(&seams, &working_set, 3);

    assert_eq!(selection.top_seams[0].seam.seam.id().as_str(), touched_id);
    assert_eq!(
        selection.top_seams[0].why_now.reason,
        AgentBriefWhyNowReason::ChangedLineIntersectsSeam
    );
    assert_eq!(
        selection.top_seams[1].why_now.reason,
        AgentBriefWhyNowReason::SameFileSeam
    );
}

#[test]
fn agent_brief_selector_caps_file_scope_deterministically() {
    let seams = vec![
        classified(
            "src/pricing.rs",
            10,
            "pricing::a",
            "a",
            SeamGripClass::ReachableUnrevealed,
        ),
        classified(
            "src/pricing.rs",
            11,
            "pricing::b",
            "b",
            SeamGripClass::WeaklyGripped,
        ),
        classified(
            "src/pricing.rs",
            12,
            "pricing::c",
            "c",
            SeamGripClass::Ungripped,
        ),
    ];
    let weak_id = seams[1].seam.id().as_str().to_string();
    let ungripped_id = seams[2].seam.id().as_str().to_string();
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/pricing.rs")]);

    let selection = select(&seams, &working_set, 2);

    assert_eq!(selection.requested, 2);
    assert_eq!(selection.returned, 2);
    assert_eq!(selection.default, DEFAULT_AGENT_BRIEF_MAX_SEAMS);
    assert_eq!(selection.hard_cap, AGENT_BRIEF_HARD_MAX_SEAMS);
    assert_eq!(selected_ids(&selection), vec![weak_id, ungripped_id]);
    assert_eq!(
        selection.warnings,
        vec!["1 additional visible seams were omitted by the brief cap"]
    );
    assert!(
        selection
            .top_seams
            .iter()
            .all(|entry| entry.why_now.reason == AgentBriefWhyNowReason::SameFileSeam)
    );
}

#[test]
fn agent_brief_selector_routes_file_scoped_related_test_to_seam() {
    let mut seam = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    related_test(&mut seam, "tests/pricing.rs", 20, RelationConfidence::High);
    let seams = vec![seam];
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("tests/pricing.rs")]);

    let selection = select(&seams, &working_set, 3);

    assert_eq!(
        selection.top_seams[0].why_now.reason,
        AgentBriefWhyNowReason::ChangedTestForRelatedSeam
    );
    assert_eq!(
        selection.top_seams[0].why_now.confidence,
        AgentBriefWhyNowConfidence::Medium
    );
    assert!(
        selection.top_seams[0]
            .why_now
            .evidence
            .contains("working set includes related test")
    );
}

#[test]
fn file_level_related_test_route_credits_only_an_edited_test_when_edits_are_known() {
    // #12940: the related test (header line 20) is untouched; the diff
    // edits another test in the same file (header 60, changed line 75,
    // beyond the assertion window of the related test).
    let mut seam = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    related_test(&mut seam, "tests/pricing.rs", 20, RelationConfidence::High);
    let seams = vec![seam];
    let changed = vec![AgentBriefLine::new("tests/pricing.rs", 75)];
    let unknown = AgentBriefResolvedWorkingSet::base("main", changed.clone());
    let untouched = AgentBriefResolvedWorkingSet::base("main", changed.clone())
        .with_edited_function_headers(Some(vec![AgentBriefLine::new("tests/pricing.rs", 60)]));
    let edited = AgentBriefResolvedWorkingSet::base("main", changed)
        .with_edited_function_headers(Some(vec![AgentBriefLine::new("tests/pricing.rs", 20)]));

    let legacy = select(&seams, &unknown, 3);
    assert_eq!(
        legacy.top_seams[0].why_now.reason,
        AgentBriefWhyNowReason::ChangedTestForRelatedSeam,
        "unknown edit attribution keeps the file-level route"
    );
    let skipped = select(&seams, &untouched, 3);
    assert!(
        skipped
            .top_seams
            .iter()
            .all(|item| item.why_now.reason != AgentBriefWhyNowReason::ChangedTestForRelatedSeam),
        "an untouched related test must not raise a why-now: {:?}",
        skipped
            .top_seams
            .iter()
            .map(|item| &item.why_now)
            .collect::<Vec<_>>()
    );
    let credited = select(&seams, &edited, 3);
    assert_eq!(
        credited.top_seams[0].why_now.reason,
        AgentBriefWhyNowReason::ChangedTestForRelatedSeam
    );
    assert!(
        credited.top_seams[0]
            .why_now
            .evidence
            .contains("working set includes related test")
    );
}

#[test]
fn proximity_only_relation_to_a_changed_test_raises_no_related_test_why_now() {
    // #12940: a test edited on its header line relates to the seam only by
    // sharing a module directory; that is not a reason to surface it.
    let changed = vec![AgentBriefLine::new("tests/pricing.rs", 20)];
    for (reason, expect_related) in [
        (
            crate::analysis::test_grip_evidence::RelationReason::SameModule,
            false,
        ),
        (
            crate::analysis::test_grip_evidence::RelationReason::SameTestFile,
            false,
        ),
        (
            crate::analysis::test_grip_evidence::RelationReason::WeakTokenSubstring,
            false,
        ),
        (
            crate::analysis::test_grip_evidence::RelationReason::DirectOwnerCall,
            true,
        ),
    ] {
        let mut seam = classified(
            "src/pricing.rs",
            88,
            "pricing::discounted_total",
            "amount >= discount_threshold",
            SeamGripClass::WeaklyGripped,
        );
        related_test(&mut seam, "tests/pricing.rs", 20, RelationConfidence::High);
        Arc::make_mut(&mut seam.evidence.related_tests[0]).relation_reason = reason;
        let seams = vec![seam];
        let working_set = AgentBriefResolvedWorkingSet::base("main", changed.clone());
        let selection = select(&seams, &working_set, 3);
        let related = selection
            .top_seams
            .iter()
            .any(|item| item.why_now.reason == AgentBriefWhyNowReason::ChangedTestForRelatedSeam);
        assert_eq!(related, expect_related, "{reason:?}");
    }
}

#[test]
fn agent_brief_selector_routes_changed_owner_function_to_seam() {
    let seams = vec![classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    )];
    let working_set = AgentBriefResolvedWorkingSet::diff(
        "change.diff",
        vec![AgentBriefLine::new("src/pricing.rs", 91)],
    )
    .with_changed_owners(vec![AgentBriefChangedOwner::new(
        "src/pricing.rs",
        91,
        "pricing::discounted_total",
    )]);

    let selection = select(&seams, &working_set, 3);

    assert_eq!(
        selection.top_seams[0].why_now.reason,
        AgentBriefWhyNowReason::ChangedOwnerFunction
    );
    assert_eq!(
        selection.top_seams[0].why_now.confidence,
        AgentBriefWhyNowConfidence::High
    );
    assert!(
        selection.top_seams[0]
            .why_now
            .evidence
            .contains("inside owner pricing::discounted_total")
    );
}

#[test]
fn agent_brief_selector_routes_changed_related_test_line_to_seam() {
    let mut seam = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    related_test(&mut seam, "tests/pricing.rs", 20, RelationConfidence::High);
    let seams = vec![seam];
    let working_set = AgentBriefResolvedWorkingSet::diff(
        "change.diff",
        vec![AgentBriefLine::new("tests/pricing.rs", 20)],
    );

    let selection = select(&seams, &working_set, 3);

    assert_eq!(
        selection.top_seams[0].why_now.reason,
        AgentBriefWhyNowReason::ChangedTestForRelatedSeam
    );
    assert_eq!(
        selection.top_seams[0].why_now.confidence,
        AgentBriefWhyNowConfidence::High
    );
    assert!(
        selection.top_seams[0]
            .why_now
            .evidence
            .contains("intersects related test")
    );
}

#[test]
fn agent_brief_selector_routes_changed_assertion_near_related_test_to_seam() {
    let mut seam = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    related_test(&mut seam, "tests/pricing.rs", 20, RelationConfidence::High);
    let seams = vec![seam];
    let working_set = AgentBriefResolvedWorkingSet::diff(
        "change.diff",
        vec![AgentBriefLine::new("tests/pricing.rs", 24)],
    );

    let selection = select(&seams, &working_set, 3);

    assert_eq!(
        selection.top_seams[0].why_now.reason,
        AgentBriefWhyNowReason::ChangedAssertionNearRelatedTest
    );
    assert_eq!(
        selection.top_seams[0].why_now.confidence,
        AgentBriefWhyNowConfidence::Medium
    );
    assert!(
        selection.top_seams[0]
            .why_now
            .evidence
            .contains("is near related test")
    );
}

#[test]
fn agent_brief_selector_ranks_assertion_near_related_test_before_file_only_related_test() {
    let mut broad = classified(
        "src/a.rs",
        88,
        "pricing::broad_file_match",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    related_test(&mut broad, "tests/shared.rs", 1, RelationConfidence::High);
    let mut assertion = classified(
        "src/z.rs",
        88,
        "pricing::assertion_match",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    related_test(
        &mut assertion,
        "tests/shared.rs",
        20,
        RelationConfidence::High,
    );
    let assertion_id = assertion.seam.id().as_str().to_string();
    let seams = vec![broad, assertion];
    let working_set = AgentBriefResolvedWorkingSet::diff(
        "change.diff",
        vec![AgentBriefLine::new("tests/shared.rs", 24)],
    );

    let selection = select(&seams, &working_set, 2);

    assert_eq!(selection.top_seams[0].seam.seam.id().as_str(), assertion_id);
    assert_eq!(
        selection.top_seams[0].why_now.reason,
        AgentBriefWhyNowReason::ChangedAssertionNearRelatedTest
    );
}

#[test]
fn agent_brief_selector_uses_default_limit_when_zero_is_requested() {
    let seams = vec![
        classified(
            "src/pricing.rs",
            10,
            "pricing::a",
            "a",
            SeamGripClass::WeaklyGripped,
        ),
        classified(
            "src/pricing.rs",
            11,
            "pricing::b",
            "b",
            SeamGripClass::Ungripped,
        ),
        classified(
            "src/pricing.rs",
            12,
            "pricing::c",
            "c",
            SeamGripClass::ReachableUnrevealed,
        ),
        classified(
            "src/pricing.rs",
            13,
            "pricing::d",
            "d",
            SeamGripClass::WeaklyGripped,
        ),
    ];
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/pricing.rs")]);

    let selection = select(&seams, &working_set, 0);

    assert_eq!(selection.requested, 0);
    assert_eq!(selection.returned, DEFAULT_AGENT_BRIEF_MAX_SEAMS);
    assert_eq!(selection.top_seams.len(), DEFAULT_AGENT_BRIEF_MAX_SEAMS);
    assert_eq!(
        selection.warnings,
        vec!["1 additional visible seams were omitted by the brief cap"]
    );
}

#[test]
fn agent_brief_grip_priority_matches_spec_order() {
    let priorities = [
        (SeamGripClass::WeaklyGripped, 0),
        (SeamGripClass::Ungripped, 1),
        (SeamGripClass::ReachableUnrevealed, 2),
        (SeamGripClass::ActivationUnknown, 3),
        (SeamGripClass::PropagationUnknown, 4),
        (SeamGripClass::ObservationUnknown, 5),
        (SeamGripClass::DiscriminationUnknown, 6),
        (SeamGripClass::Opaque, 7),
        (SeamGripClass::StronglyGripped, 8),
        (SeamGripClass::Intentional, 9),
        (SeamGripClass::Suppressed, 10),
    ];

    for (class, expected) in priorities {
        assert_eq!(grip_priority(class), expected);
    }
}

#[test]
fn agent_brief_severity_priority_prefers_warning_before_info_note_and_off() {
    assert_eq!(severity_priority(ConfigSeverity::Warning), 0);
    assert_eq!(severity_priority(ConfigSeverity::Info), 1);
    assert_eq!(severity_priority(ConfigSeverity::Note), 2);
    assert_eq!(severity_priority(ConfigSeverity::Off), 3);
}

#[test]
fn agent_brief_selector_uses_related_test_confidence_before_path() {
    let mut low = classified(
        "src/a.rs",
        88,
        "pricing::low_confidence",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    related_test(&mut low, "tests/shared.rs", 20, RelationConfidence::Low);
    let mut high = classified(
        "src/z.rs",
        88,
        "pricing::high_confidence",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    related_test(&mut high, "tests/shared.rs", 20, RelationConfidence::High);
    let high_id = high.seam.id().as_str().to_string();
    let seams = vec![low, high];
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("tests/shared.rs")]);

    let selection = select(&seams, &working_set, 2);

    assert_eq!(selection.top_seams[0].seam.seam.id().as_str(), high_id);
}

#[test]
fn agent_brief_selector_uses_repo_fallback_when_working_set_has_no_match() {
    let seam = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    let seam_id = seam.seam.id().as_str().to_string();
    let seams = vec![seam];
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/other.rs")]);

    let selection = select(&seams, &working_set, 3);

    assert_eq!(selected_ids(&selection), vec![seam_id]);
    assert_eq!(
        selection.top_seams[0].why_now.reason,
        AgentBriefWhyNowReason::RepoActionableFallback
    );
    assert_eq!(
        selection.top_seams[0].why_now.confidence,
        AgentBriefWhyNowConfidence::Low
    );
}

#[test]
fn agent_brief_scope_degradation_warning_fires_on_files_fallback() {
    let seam = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    let seams = vec![seam];
    // Request --files with a path that has no seams → triggers fallback
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/other.rs")]);

    let selection = select(&seams, &working_set, 3);

    assert_eq!(
        selection.warnings,
        vec![
            "No seams matched the requested scope (source: files); showing all \
                 repo-actionable seams instead — this is NOT a scoped result."
        ]
    );
    // Candidates must still be present (fail-open)
    assert!(!selection.top_seams.is_empty());
}

#[test]
fn agent_brief_scope_degradation_warning_fires_on_base_fallback() {
    let seam = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    let seams = vec![seam];
    // --base with an empty changed_lines list matches no seams → triggers fallback
    let working_set = AgentBriefResolvedWorkingSet::base("origin/main", vec![]);

    let selection = select(&seams, &working_set, 3);

    assert_eq!(
        selection.warnings,
        vec![
            "No seams matched the requested scope (source: base); showing all \
                 repo-actionable seams instead — this is NOT a scoped result."
        ]
    );
    assert!(!selection.top_seams.is_empty());
}

#[test]
fn agent_brief_scope_degradation_warning_does_not_promise_an_empty_fallback() {
    let seam = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::StronglyGripped,
    );
    let seams = vec![seam];
    let working_set = AgentBriefResolvedWorkingSet::base("origin/main", vec![]);

    let selection = select(&seams, &working_set, 3);

    assert!(selection.top_seams.is_empty());
    assert_eq!(
        selection.warnings,
        vec![
            "No seams matched the requested scope (source: base), and no other \
                 agent-actionable seam in the analyzed inventory is visible under the \
                 current config."
        ]
    );
}

#[test]
fn agent_brief_scope_degradation_warning_absent_when_working_set_matches() {
    let seam = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    let seams = vec![seam];
    // --files pointing at the file that DOES contain the seam → genuine match
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/pricing.rs")]);

    let selection = select(&seams, &working_set, 3);

    assert!(
        !selection
            .top_seams
            .iter()
            .any(|s| s.why_now.reason == AgentBriefWhyNowReason::RepoActionableFallback),
        "expected scoped result, not fallback"
    );
    assert!(
        selection.warnings.is_empty(),
        "expected no scope-degradation warning for genuine match"
    );
}

#[test]
fn agent_brief_scope_degradation_warning_absent_when_no_working_set() {
    // --seam-id path: allow_fallback is false, no degradation warning even if
    // the seam isn't found (a different, specific warning fires instead)
    let seam = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    let seams = vec![seam];
    let working_set = AgentBriefResolvedWorkingSet::seam_id("missing-seam");

    let selection = select(&seams, &working_set, 3);

    assert!(
        !selection
            .warnings
            .iter()
            .any(|w| w.contains("NOT a scoped result")),
        "scope-degradation warning must not fire for seam_id path"
    );
}

#[test]
fn agent_brief_selector_uses_configured_severity_before_grip_priority() -> Result<(), String> {
    let weak = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    let ungripped = classified(
        "src/pricing.rs",
        89,
        "pricing::taxed_total",
        "tax > 0",
        SeamGripClass::Ungripped,
    );
    let ungripped_id = ungripped.seam.id().as_str().to_string();
    let seams = vec![weak, ungripped];
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/pricing.rs")]);
    let config = tests_only_parse(
        r#"
[severity.seams]
weakly_gripped = "note"
ungripped = "warning"
"#,
    )?;

    let selection = select_with_config(&seams, &working_set, 2, &config);

    assert_eq!(selection.top_seams[0].seam.seam.id().as_str(), ungripped_id);
    Ok(())
}

#[test]
fn same_file_seam_outside_hunks_and_owners_still_matches_working_set() {
    // #9301: a seam in a changed file that no hunk or owner touches is
    // not silently skipped; it matches at the same-file priority, so its
    // absence from guidance cannot be mistaken for "not evaluated".
    let untouched = classified(
        "src/pricing.rs",
        12,
        "pricing::below_threshold",
        "amount < discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    let seams = vec![untouched];
    let working_set = AgentBriefResolvedWorkingSet::diff(
        "change.diff",
        vec![AgentBriefLine::new("src/pricing.rs", 88)],
    );
    let selection = select(&seams, &working_set, 3);
    assert_eq!(selection.top_seams.len(), 1);
    assert_eq!(
        selection.top_seams[0].why_now.reason,
        AgentBriefWhyNowReason::SameFileSeam
    );
    assert_eq!(selection.omitted_by_policy, 0);
}

#[test]
fn selection_counts_every_policy_omission_in_omitted_by_policy() -> Result<(), String> {
    let seams = (0..13)
        .map(|index| {
            classified(
                "src/pricing.rs",
                10 + index,
                &format!("pricing::case_{index}"),
                &format!("amount > {index}"),
                SeamGripClass::WeaklyGripped,
            )
        })
        .collect::<Vec<_>>();
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/pricing.rs")]);
    let config = tests_only_parse("[severity.seams]\nweakly_gripped = \"off\"\n")?;
    let selection = select_with_config(&seams, &working_set, 3, &config);
    assert!(selection.top_seams.is_empty());
    // More than the named-omission limit, so the sum must include both
    // the named and the counted-only omissions.
    assert_eq!(selection.omitted_by_policy, 13);
    // #14082: configured off is a choice, not a seam ripr could not judge.
    assert_eq!(selection.omitted_static_limited, 0);
    // #18050: a configured-off weak seam is not evidence of resolution.
    assert_eq!(selection.omitted_strongly_gripped, 0);
    let class = SeamGripClass::Ungripped;
    for unknown in [
        SeamGripClass::ActivationUnknown,
        SeamGripClass::PropagationUnknown,
        SeamGripClass::ObservationUnknown,
        SeamGripClass::DiscriminationUnknown,
        SeamGripClass::Opaque,
    ] {
        // A class that is itself a static limitation was not judged
        // either, unless the user configured it off.
        assert!(AgentBriefOmission::NotActionable(unknown).is_static_limited());
        assert!(!AgentBriefOmission::ConfiguredOff(unknown).is_static_limited());
    }
    for (omission, limited) in [
        (AgentBriefOmission::ConfiguredOff(class), false),
        (
            AgentBriefOmission::NotActionable(SeamGripClass::StronglyGripped),
            false,
        ),
        (AgentBriefOmission::EvidenceLimited(class), true),
        (AgentBriefOmission::PanicOutcomeUnresolved(class), true),
        (AgentBriefOmission::FrameworkOracleUnresolved(class), true),
    ] {
        assert_eq!(omission.is_static_limited(), limited, "{omission:?}");
    }
    // An explicit --seam request never reaches review-comments (its
    // scope is not diff-scoped), so its fixed 0 cannot enable a false
    // resolution.
    Ok(())
}

/// #18050: strongly gripped seams omitted by policy (default `off`, or a
/// visible severity that is still not a gap) are counted apart, so baseline
/// diff can tell "evaluated and strong" from "dropped unread".
#[test]
fn selection_counts_strongly_gripped_policy_omissions_apart() -> Result<(), String> {
    let seams = vec![
        classified(
            "src/pricing.rs",
            10,
            "pricing::strong_a",
            "amount > 1",
            SeamGripClass::StronglyGripped,
        ),
        classified(
            "src/pricing.rs",
            11,
            "pricing::strong_b",
            "amount > 2",
            SeamGripClass::StronglyGripped,
        ),
        classified(
            "src/pricing.rs",
            12,
            "pricing::weak",
            "amount > 3",
            SeamGripClass::WeaklyGripped,
        ),
    ];
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/pricing.rs")]);
    for config_text in ["", "[severity.seams]\nstrongly_gripped = \"note\"\n"] {
        let config = tests_only_parse(config_text)?;
        let selection = select_with_config(&seams, &working_set, 3, &config);
        assert_eq!(selection.top_seams.len(), 1, "{config_text:?}");
        assert_eq!(selection.omitted_by_policy, 2, "{config_text:?}");
        assert_eq!(selection.omitted_strongly_gripped, 2, "{config_text:?}");
    }
    let config = tests_only_parse("[severity.seams]\nweakly_gripped = \"off\"\n")?;
    let selection = select_with_config(&seams, &working_set, 3, &config);
    assert_eq!(selection.omitted_by_policy, 3);
    assert_eq!(selection.omitted_strongly_gripped, 2);
    for (omission, strong) in [
        (
            AgentBriefOmission::ConfiguredOff(SeamGripClass::StronglyGripped),
            true,
        ),
        (
            AgentBriefOmission::NotActionable(SeamGripClass::StronglyGripped),
            true,
        ),
        (
            AgentBriefOmission::ConfiguredOff(SeamGripClass::WeaklyGripped),
            false,
        ),
        (
            AgentBriefOmission::NotActionable(SeamGripClass::Intentional),
            false,
        ),
        (
            AgentBriefOmission::NotActionable(SeamGripClass::Suppressed),
            false,
        ),
        (
            AgentBriefOmission::EvidenceLimited(SeamGripClass::WeaklyGripped),
            false,
        ),
    ] {
        assert_eq!(omission.is_strongly_gripped(), strong, "{omission:?}");
    }
    Ok(())
}

#[test]
fn agent_brief_selector_omits_configured_off_working_set_seam() -> Result<(), String> {
    let seam = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    let fallback = classified(
        "src/tax.rs",
        12,
        "tax::total",
        "tax > 0",
        SeamGripClass::Ungripped,
    );
    let seams = vec![seam, fallback];
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/pricing.rs")]);
    let config = tests_only_parse(
        r#"
[severity.seams]
weakly_gripped = "off"
"#,
    )?;

    let selection = select_with_config(&seams, &working_set, 3, &config);

    assert!(selection.top_seams.is_empty());
    assert_eq!(
        selection.warnings,
        vec![format!(
            "seam {} at src/pricing.rs:88 is configured off for weakly_gripped seams and is not included in agent brief results",
            seams[0].seam.id().as_str()
        )]
    );
    Ok(())
}

#[test]
fn agent_brief_selector_omits_configured_off_explicit_seam_without_fallback() -> Result<(), String>
{
    let hidden = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    let hidden_id = hidden.seam.id().as_str().to_string();
    let fallback = classified(
        "src/tax.rs",
        12,
        "tax::total",
        "tax > 0",
        SeamGripClass::Ungripped,
    );
    let seams = vec![hidden, fallback];
    let config = tests_only_parse(
        r#"
[severity.seams]
weakly_gripped = "off"
"#,
    )?;

    let selection = select_with_config(
        &seams,
        &AgentBriefResolvedWorkingSet::seam_id(&hidden_id),
        3,
        &config,
    );

    assert!(selection.top_seams.is_empty());
    assert_eq!(
        selection.warnings,
        vec![format!(
            "requested seam_id {hidden_id} is configured off for weakly_gripped seams and is not included in agent brief results"
        )]
    );
    Ok(())
}

#[test]
fn agent_brief_selector_warns_when_explicit_seam_is_missing() {
    let seam = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    let seams = vec![seam];

    let selection = select(
        &seams,
        &AgentBriefResolvedWorkingSet::seam_id("missing-seam"),
        3,
    );

    assert!(selection.top_seams.is_empty());
    assert_eq!(
        selection.warnings,
        vec!["requested seam_id missing-seam was not found"]
    );
}

#[test]
fn agent_brief_selector_warns_when_explicit_seam_is_hidden() {
    let hidden = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::StronglyGripped,
    );
    let seam_id = hidden.seam.id().as_str().to_string();
    let seams = vec![hidden];

    let selection = select(&seams, &AgentBriefResolvedWorkingSet::seam_id(&seam_id), 3);

    assert!(selection.top_seams.is_empty());
    assert_eq!(
        selection.warnings,
        vec![format!(
            "requested seam_id {seam_id} is configured off for strongly_gripped seams and is not included in agent brief results"
        )]
    );
}

#[test]
fn agent_brief_selector_normalizes_windows_style_paths() {
    let seam = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    let seams = vec![seam];
    let working_set =
        AgentBriefResolvedWorkingSet::files(vec![PathBuf::from(".\\src\\pricing.rs")]);

    let selection = select(&seams, &working_set, 3);

    assert_eq!(
        selection.top_seams[0].why_now.reason,
        AgentBriefWhyNowReason::SameFileSeam
    );
}

pub(super) fn weak_at(file: &str, line: usize, owner: &str) -> ClassifiedSeam {
    classified(
        file,
        line,
        owner,
        &format!("amount >= {line}"),
        SeamGripClass::WeaklyGripped,
    )
}

#[test]
fn changed_scope_that_fills_the_slots_selects_the_same_seams_as_the_full_scope() {
    // Ten actionable seams on changed lines, one in a changed owner,
    // and three that only match through the same file or a changed
    // related test: those sort after every changed-line seam.
    let mut seams = (10..20)
        .map(|line| weak_at("src/pricing.rs", line, "pricing::discounted_total"))
        .collect::<Vec<_>>();
    seams.push(weak_at("src/pricing.rs", 40, "pricing::taxed_total"));
    seams.push(classified(
        "src/pricing.rs",
        60,
        "pricing::rounding",
        "cents > 0",
        SeamGripClass::Ungripped,
    ));
    let mut caller = weak_at("src/caller.rs", 5, "caller::checkout");
    related_test(&mut caller, "tests/sample.rs", 7, RelationConfidence::High);
    seams.push(caller);
    let mut changed_lines = (10..20)
        .map(|line| AgentBriefLine::new("src/pricing.rs", line))
        .collect::<Vec<_>>();
    changed_lines.push(AgentBriefLine::new("src/pricing.rs", 41));
    changed_lines.push(AgentBriefLine::new("tests/sample.rs", 7));
    let working_set =
        AgentBriefResolvedWorkingSet::base("main", changed_lines).with_changed_owners(vec![
            AgentBriefChangedOwner::new("src/pricing.rs", 41, "pricing::taxed_total"),
        ]);
    let config = RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let scope = AgentBriefChangedScope::new(&working_set);

    let first = seams
        .iter()
        .filter(|entry| scope.contains(&entry.seam))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(first.len(), 11, "changed lines plus the changed owner");
    assert!(scope.fills_selection(&first, 10, policy));

    let full = select(&seams, &working_set, 10);
    let staged = select(&first, &working_set, 10);
    assert!(
        full.top_seams
            .iter()
            .all(|entry| scope.contains(&entry.seam.seam)),
        "the full-scope top seams must all come from the changed scope"
    );
    assert_eq!(selected_ids(&staged), selected_ids(&full));
}

#[test]
fn changed_scope_does_not_fill_the_slots_with_hidden_or_too_few_seams() {
    let mut seams = (10..19)
        .map(|line| weak_at("src/pricing.rs", line, "pricing::discounted_total"))
        .collect::<Vec<_>>();
    seams.push(classified(
        "src/pricing.rs",
        19,
        "pricing::discounted_total",
        "amount >= 19",
        SeamGripClass::StronglyGripped,
    ));
    let changed_lines = (10..20)
        .map(|line| AgentBriefLine::new("src/pricing.rs", line))
        .collect::<Vec<_>>();
    let working_set = AgentBriefResolvedWorkingSet::base("main", changed_lines);
    let config = RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let scope = AgentBriefChangedScope::new(&working_set);

    assert!(seams.iter().all(|entry| scope.contains(&entry.seam)));
    assert!(
        !scope.fills_selection(&seams, 10, policy),
        "nine selectable seams cannot fill ten slots"
    );
    assert!(scope.fills_selection(&seams, 9, policy));

    let explicit = AgentBriefResolvedWorkingSet::seam_id(seams[0].seam.id().as_str());
    assert!(!AgentBriefChangedScope::new(&explicit).fills_selection(&seams, 1, policy));
}

#[test]
fn changed_owner_seam_routed_through_a_changed_related_test_does_not_fill_a_slot() {
    // A changed-owner seam whose related test's exact line also
    // changed sorts at the related-test priority, where unevaluated
    // caller seams can outrank it; it must not count toward the slots.
    let mut seams = (10..19)
        .map(|line| weak_at("src/pricing.rs", line, "pricing::discounted_total"))
        .collect::<Vec<_>>();
    let mut owner_seam = weak_at("src/pricing.rs", 40, "pricing::taxed_total");
    related_test(
        &mut owner_seam,
        "tests/sample.rs",
        7,
        RelationConfidence::High,
    );
    seams.push(owner_seam);
    let mut changed_lines = (10..19)
        .map(|line| AgentBriefLine::new("src/pricing.rs", line))
        .collect::<Vec<_>>();
    changed_lines.push(AgentBriefLine::new("src/pricing.rs", 41));
    changed_lines.push(AgentBriefLine::new("tests/sample.rs", 7));
    let working_set =
        AgentBriefResolvedWorkingSet::base("main", changed_lines).with_changed_owners(vec![
            AgentBriefChangedOwner::new("src/pricing.rs", 41, "pricing::taxed_total"),
        ]);
    let config = RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let scope = AgentBriefChangedScope::new(&working_set);

    assert!(seams.iter().all(|entry| scope.contains(&entry.seam)));
    let owner_pick = select(&seams, &working_set, 10)
        .top_seams
        .into_iter()
        .find(|entry| entry.seam.seam.owner() == "pricing::taxed_total")
        .map(|entry| entry.why_now.reason);
    assert_eq!(
        owner_pick,
        Some(AgentBriefWhyNowReason::ChangedTestForRelatedSeam),
        "fixture must route the owner seam through its changed related test"
    );
    assert!(!scope.fills_selection(&seams, 10, policy));
    assert!(scope.fills_selection(&seams, 9, policy));
}

#[test]
fn hidden_matching_seams_past_the_named_bound_are_counted_per_reason() -> Result<(), String> {
    let mut seams = (1..=12)
        .map(|line| weak_at("src/pricing.rs", line, "pricing::discounted_total"))
        .collect::<Vec<_>>();
    seams.push(classified(
        "src/pricing.rs",
        13,
        "pricing::discounted_total",
        "flag",
        SeamGripClass::StronglyGripped,
    ));
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/pricing.rs")]);
    let config = tests_only_parse(
        r#"
[severity.seams]
weakly_gripped = "off"
"#,
    )?;

    let selection = select_with_config(&seams, &working_set, 3, &config);

    assert!(selection.top_seams.is_empty());
    // The ten named seams share one reason, so they share one sentence.
    let named = selection.warnings[0]
        .strip_prefix("seams ")
        .and_then(|rest| {
            rest.strip_suffix(
                " are configured off for weakly_gripped seams and are not included in agent brief results",
            )
        })
        .ok_or_else(|| format!("grouped named warning: {:?}", selection.warnings))?;
    assert_eq!(named.split(", ").count(), AGENT_BRIEF_MAX_NAMED_OMISSIONS);
    assert_eq!(
        selection.warnings[1..],
        [
            "2 more matching seams are configured off for weakly_gripped seams and not \
                 included in agent brief results",
            "1 more matching seam is configured off for strongly_gripped seams and not \
                 included in agent brief results",
        ]
    );
    Ok(())
}

#[test]
fn agent_brief_selector_omits_static_limitation_seams_as_repair_targets() {
    // #6775: static limitations (opaque and the four *_unknown classes)
    // name evidence the analyzer could not establish, so the brief must
    // not select them as repair targets — pilot withholds the same
    // classes from its ranking (#5497). Omitted seams are named in
    // warnings, never silently dropped.
    for class in [
        SeamGripClass::ActivationUnknown,
        SeamGripClass::PropagationUnknown,
        SeamGripClass::ObservationUnknown,
        SeamGripClass::DiscriminationUnknown,
        SeamGripClass::Opaque,
    ] {
        let limited = classified(
            "src/pricing.rs",
            88,
            "pricing::discounted_total",
            "amount >= discount_threshold",
            class,
        );
        let limited_id = limited.seam.id().as_str().to_string();
        let gap = classified(
            "src/pricing.rs",
            101,
            "pricing::taxed_total",
            "amount > 0",
            SeamGripClass::WeaklyGripped,
        );
        let gap_id = gap.seam.id().as_str().to_string();
        let seams = vec![limited, gap];
        let working_set =
            AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/pricing.rs")]);

        let selection = select(&seams, &working_set, 3);

        assert_eq!(
            selected_ids(&selection),
            vec![gap_id],
            "{class:?} must not be selected as a repair target"
        );
        assert_eq!(
            selection.warnings,
            vec![format!(
                "seam {limited_id} at src/pricing.rs:88 is {} and is not included in agent brief results",
                class.as_str()
            )],
            "{class:?} omission must be named honestly"
        );
    }
}

#[test]
fn agent_brief_selector_warns_when_explicit_seam_is_static_limitation() {
    // #6775: an explicit lookup of a static-limitation seam is refused
    // with the same named omission reason as other hidden classes.
    for class in [
        SeamGripClass::ActivationUnknown,
        SeamGripClass::PropagationUnknown,
        SeamGripClass::ObservationUnknown,
        SeamGripClass::DiscriminationUnknown,
        SeamGripClass::Opaque,
    ] {
        let limited = classified(
            "src/pricing.rs",
            88,
            "pricing::discounted_total",
            "amount >= discount_threshold",
            class,
        );
        let seam_id = limited.seam.id().as_str().to_string();
        let seams = vec![limited];

        let selection = select(&seams, &AgentBriefResolvedWorkingSet::seam_id(&seam_id), 3);

        assert!(
            selection.top_seams.is_empty(),
            "{class:?} must not be selected as a repair target"
        );
        assert_eq!(
            selection.warnings,
            vec![format!(
                "requested seam_id {seam_id} is {} and is not included in agent brief results",
                class.as_str()
            )],
            "{class:?} omission must be named honestly"
        );
    }
}

#[test]
fn agent_brief_omits_gap_class_seams_when_is_static_limited_marks_them() {
    let mut limited = classified(
        "src/pricing.rs",
        88,
        "pricing::discounted_total",
        "amount >= discount_threshold",
        SeamGripClass::WeaklyGripped,
    );
    limited.evidence.propagate = stage(StageState::Unknown);
    let gap = classified(
        "src/pricing.rs",
        101,
        "pricing::taxed_total",
        "amount >= tax_threshold",
        SeamGripClass::Ungripped,
    );
    let seams = vec![limited, gap];
    let selection = select(
        &seams,
        &AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/pricing.rs")]),
        3,
    );
    assert_eq!(selection.top_seams.len(), 1);
    assert_eq!(selection.top_seams[0].seam.class, SeamGripClass::Ungripped);
    assert!(
        selection.warnings.iter().any(|warning| warning
            .contains("is weakly_gripped but its evidence is opaque or unknown at a stage")),
        "{:?}",
        selection.warnings
    );
}

#[test]
fn changed_scope_static_limited_gap_seams_are_itemized_in_both_selection_paths()
-> Result<(), String> {
    // #13892: an owner no test calls, whose boundary operand is computed,
    // is withheld as a static limitation. On a changed line it must be
    // itemized for PR guidance, not only counted.
    let mut withheld = classified(
        "src/pricing.rs",
        3,
        "pricing::untested_rounding",
        "cents % 100 > 49",
        SeamGripClass::Ungripped,
    );
    withheld.evidence.reach = stage(StageState::No);
    withheld.evidence.activate = stage(StageState::Unknown);
    withheld.evidence.activate.summary = "activation_boundary_input_unresolved: Boundary activation operands are local or computed for seam `cents % 100 > 49`; add analyzer support for local/computed boundary operand resolution before emitting an actionable repair packet".to_string();
    // Same file, off the changed lines: not changed behavior.
    let mut same_file = classified(
        "src/pricing.rs",
        40,
        "pricing::other",
        "n > 1",
        SeamGripClass::WeaklyGripped,
    );
    same_file.evidence.propagate = stage(StageState::Unknown);
    // On a changed line but configured off (strongly gripped by default)
    // or acknowledged as intentional: neither is a withheld gap.
    let configured_off = classified(
        "src/pricing.rs",
        7,
        "pricing::tested",
        "n >= 2",
        SeamGripClass::StronglyGripped,
    );
    let not_gap = classified(
        "src/pricing.rs",
        8,
        "pricing::intended",
        "n >= 3",
        SeamGripClass::Intentional,
    );
    // #20315: a `*_unknown` class names a static limitation, so it is
    // itemized like the evidence-limited gap class above.
    let unknown = classified(
        "src/pricing.rs",
        9,
        "pricing::unknown",
        "n >= 4",
        SeamGripClass::ActivationUnknown,
    );
    let seams = vec![same_file, configured_off, not_gap, withheld, unknown];
    let working_set = AgentBriefResolvedWorkingSet::base(
        "main",
        [3, 7, 8, 9]
            .into_iter()
            .map(|line| AgentBriefLine::new("src/pricing.rs", line))
            .collect(),
    );
    let expected_id = seams[3].seam.id().as_str().to_string();

    let direct = select(&seams, &working_set, 3);
    assert_eq!(direct.omitted_by_policy, 5);
    assert_eq!(direct.withheld_changed_gaps.len(), 2, "{direct:?}");
    let limited = &direct.withheld_changed_gaps[1];
    assert_eq!(limited.seam_id, seams[4].seam.id().as_str());
    assert_eq!(limited.class, "activation_unknown");
    assert!(limited.on_changed_line);
    let gap = &direct.withheld_changed_gaps[0];
    assert_eq!(gap.seam_id, expected_id);
    assert_eq!(gap.file, PathBuf::from("src/pricing.rs"));
    assert_eq!(gap.line, 3);
    assert!(
        gap.message.contains("activation_boundary_input_unresolved")
            && gap.class == "ungripped"
            && gap.message.contains("Changed no_static_path seam")
            && gap.message.contains("pricing::untested_rounding")
            && gap.message.contains("not evidence the gap is resolved"),
        "{}",
        gap.message
    );

    let config = RiprConfig::default();
    let mut bounded =
        BoundedAgentBrief::new(&working_set, 3, AgentBriefPolicy::from_config(&config))?;
    for (ordinal, entry) in seams.iter().enumerate().rev() {
        bounded.observe(ordinal, entry.clone())?;
    }
    let streamed = bounded.selection()?;
    assert_eq!(streamed.withheld_changed_gaps, direct.withheld_changed_gaps);
    Ok(())
}

#[test]
fn a_switched_off_changed_gap_is_itemized_in_both_selection_paths() -> Result<(), String> {
    // #21216: the class is off for every seam here, but only the gap on the
    // changed line is changed behavior a reader must hear about.
    let config = tests_only_parse("[severity.seams]\nweakly_gripped = \"off\"\n")?;
    let seams = vec![
        classified(
            "src/pricing.rs",
            40,
            "pricing::other",
            "n > 1",
            SeamGripClass::WeaklyGripped,
        ),
        classified(
            "src/pricing.rs",
            3,
            "pricing::total",
            "n >= 100",
            SeamGripClass::WeaklyGripped,
        ),
    ];
    let working_set =
        AgentBriefResolvedWorkingSet::base("main", vec![AgentBriefLine::new("src/pricing.rs", 3)]);
    let direct = select_with_config(&seams, &working_set, 3, &config);
    assert_eq!(direct.withheld_changed_gaps.len(), 1, "{direct:?}");
    let gap = &direct.withheld_changed_gaps[0];
    assert_eq!((gap.line, gap.reason), (3, SEVERITY_OFF_CHANGED_GAP_REASON));
    assert!(gap.message.contains("ripr.toml"), "{}", gap.message);

    let mut bounded =
        BoundedAgentBrief::new(&working_set, 3, AgentBriefPolicy::from_config(&config))?;
    for (ordinal, entry) in seams.iter().enumerate() {
        bounded.observe(ordinal, entry.clone())?;
    }
    assert_eq!(
        bounded.selection()?.withheld_changed_gaps,
        direct.withheld_changed_gaps
    );
    Ok(())
}

#[test]
fn changed_owner_gap_is_itemized_even_when_a_related_test_line_also_changed() -> Result<(), String>
{
    // Devin on #13924: the PR edits another line inside the owner and the
    // related test's own line. The ranked why-now reason is then the
    // related-test reason, but the owner still changed, so the withheld
    // gap must still be itemized on both selection paths.
    let mut withheld = classified(
        "src/pricing.rs",
        3,
        "pricing::untested_rounding",
        "cents % 100 > 49",
        SeamGripClass::Ungripped,
    );
    withheld.evidence.reach = stage(StageState::No);
    withheld.evidence.activate = stage(StageState::Unknown);
    withheld.evidence.activate.summary = "activation_boundary_input_unresolved: Boundary activation operands are local or computed for seam `cents % 100 > 49`; add analyzer support for local/computed boundary operand resolution before emitting an actionable repair packet".to_string();
    let related = withheld
        .evidence
        .related_tests
        .first()
        .map(|test| (test.file.clone(), test.line))
        .ok_or("fixture seam has no related test")?;
    let seams = vec![withheld];
    let working_set = AgentBriefResolvedWorkingSet::base(
        "main",
        vec![
            AgentBriefLine::new("src/pricing.rs", 2),
            AgentBriefLine::new(related.0.clone(), related.1),
        ],
    )
    .with_changed_owners(vec![AgentBriefChangedOwner::new(
        "src/pricing.rs",
        2,
        "pricing::untested_rounding",
    )]);
    let normalized = NormalizedAgentBriefWorkingSet::new(&working_set);
    let why_now = why_now_for(&seams[0], &normalized).ok_or("seam must be in scope")?;
    assert_eq!(
        why_now.reason,
        AgentBriefWhyNowReason::ChangedTestForRelatedSeam,
        "fixture must exercise the ranked related-test reason"
    );

    let direct = select(&seams, &working_set, 3);
    assert_eq!(direct.withheld_changed_gaps.len(), 1, "{direct:?}");
    assert_eq!(direct.withheld_changed_gaps[0].line, 3);

    let config = RiprConfig::default();
    let mut bounded =
        BoundedAgentBrief::new(&working_set, 3, AgentBriefPolicy::from_config(&config))?;
    bounded.observe(0, seams[0].clone())?;
    let streamed = bounded.selection()?;
    assert_eq!(streamed.withheld_changed_gaps, direct.withheld_changed_gaps);
    Ok(())
}

fn arm_seam(line: usize, expression: &str) -> ClassifiedSeam {
    let mut entry = classified(
        "src/lib.rs",
        line,
        "price",
        expression,
        SeamGripClass::WeaklyGripped,
    );
    entry.seam = RepoSeam::new(
        "src/lib.rs",
        "price",
        SeamKind::MatchArm,
        line * 10,
        line,
        expression,
        RequiredDiscriminator::MatchArmTaken {
            arm: expression.trim_end_matches("=>").trim().to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    entry
}

/// #14683: the brief names a head-only match-arm seam's same-line arm
/// result, read from the seam file after selection. An arm whose result
/// is a block, a head no longer on its line, a non-arm seam and an
/// unreadable file each read nothing.
#[test]
fn brief_names_a_head_only_arm_seam_result() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-agent-brief-arm-result-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("create root: {error}"))?;
    let source = "pub enum Size { Small, Medium, Large }\n\
                      \n\
                      pub fn price(size: Size) -> u32 {\n\
                      \x20   match size {\n\
                      \x20       Size::Small => { 300 }\n\
                      \x20       Size::Medium => 450,\n\
                      \x20       Size::Large => 600,\n\
                      \x20   }\n\
                      }\n";
    std::fs::write(root.join("src/lib.rs"), source).map_err(|error| format!("write: {error}"))?;
    let seams = [
        arm_seam(6, "Size::Medium =>"),
        arm_seam(5, "Size::Small =>"),
        // The file's line 7 holds `Size::Large`, not this head.
        arm_seam(7, "Size::Huge =>"),
        classified(
            "src/lib.rs",
            6,
            "price",
            "Size::Medium =>",
            SeamGripClass::WeaklyGripped,
        ),
    ];
    let mut selection = AgentBriefSelection {
        requested: 4,
        returned: 4,
        default: DEFAULT_AGENT_BRIEF_MAX_SEAMS,
        hard_cap: AGENT_BRIEF_HARD_MAX_SEAMS,
        top_seams: seams
            .iter()
            .map(|seam| {
                selected(
                    seam,
                    AgentBriefWhyNow {
                        reason: AgentBriefWhyNowReason::SameFileSeam,
                        confidence: AgentBriefWhyNowConfidence::Medium,
                        evidence: "working set includes src/lib.rs".to_string(),
                    },
                )
            })
            .collect(),
        warnings: Vec::new(),
        omitted_by_cap: 0,
        omitted_by_policy: 0,
        omitted_static_limited: 0,
        omitted_strongly_gripped: 0,
        omitted_unresolved_owners: Default::default(),
        omitted_unresolved_new_owners: Default::default(),
        withheld_changed_gaps: Vec::new(),
        fully_judged_changed_functions: Vec::new(),
    };
    attach_agent_brief_arm_results(&root, &mut selection);
    let results = selection
        .top_seams
        .iter()
        .map(|selected| selected.arm_result.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(results, [Some("450"), None, None, None]);

    // An unreadable seam file names nothing.
    let missing = root.join("absent");
    for selected in &mut selection.top_seams {
        selected.arm_result = None;
    }
    attach_agent_brief_arm_results(&missing, &mut selection);
    assert!(
        selection
            .top_seams
            .iter()
            .all(|selected| selected.arm_result.is_none())
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

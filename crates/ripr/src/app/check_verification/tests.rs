#![cfg(not(ripr_lib_test_skip = "app"))]
use super::VerificationRefusal::{
    AnalysisIncomplete, NoBehaviorInScope, NoScope, OutcomeMissing, UnanalyzedWorkingTree,
    UnexposedFindingsRemain, UntrackedSourceExcluded,
};
use crate::analysis_outcome::{
    AnalysisIdentity, AnalysisOutcome, AnalysisOutcomeCounts, AnalysisOutcomeKind,
    CheckFindingsInputs,
};
use crate::app::CheckOutput;
use crate::app::tests::{check_output_with, sample_finding};
use crate::domain::{ExposureClass, Finding, LanguageId, OracleStrength, RelationReason};

fn complete_no_findings() -> Result<CheckOutput, String> {
    let mut output = check_output_with(Vec::new());
    output.analysis_outcome = Some(AnalysisOutcome::new(
        AnalysisOutcomeKind::CompleteNoFindings,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 1,
            candidate_line_count: 1,
            probe_count: 0,
            finding_count: 0,
        },
        Vec::new(),
    )?);
    Ok(output)
}

fn with_enabled_languages(
    mut output: CheckOutput,
    languages: Vec<LanguageId>,
) -> Result<CheckOutput, String> {
    let outcome = output
        .analysis_outcome
        .as_mut()
        .ok_or("fixture must carry an analysis outcome")?;
    outcome.check_findings_inputs = Some(CheckFindingsInputs {
        config_identity: String::new(),
        include_unchanged_tests: false,
        languages,
        perl_facts_used: false,
    });
    Ok(output)
}

#[test]
fn a_clean_complete_run_verifies_and_each_disclosure_refuses_alone() -> Result<(), String> {
    let clean = complete_no_findings()?.verification();
    assert!(clean.is_complete(), "{clean:?}");
    assert_eq!(clean.outcome, Some(AnalysisOutcomeKind::CompleteNoFindings));

    let mut untracked = complete_no_findings()?;
    untracked.untracked_working_tree_source_paths = vec!["src/new.rs".to_string()];
    assert_eq!(
        untracked.verification().refusals,
        vec![UntrackedSourceExcluded]
    );

    let mut stale = complete_no_findings()?;
    stale.unanalyzed_working_tree = true;
    assert_eq!(stale.verification().refusals, vec![UnanalyzedWorkingTree]);

    let mut gaps = complete_no_findings()?;
    gaps.summary.findings = 2;
    gaps.summary.exposed = 1;
    assert_eq!(gaps.verification().refusals, vec![UnexposedFindingsRemain]);
    Ok(())
}

#[test]
fn gitignored_source_is_disclosed_but_never_refuses() -> Result<(), String> {
    // The repository excludes these on purpose (`node_modules/`, `.venv/`,
    // generated output, nested worktrees); they are almost never the
    // agent's edit, and the human/GitHub/JSON notes keep naming them.
    let mut ignored = with_enabled_languages(
        complete_no_findings()?,
        vec![LanguageId::Rust, LanguageId::TypeScript, LanguageId::Python],
    )?;
    ignored.ignored_working_tree_source_paths = vec![
        "src/gen.rs".to_string(),
        "node_modules/pkg/index.js".to_string(),
        ".venv/lib/site.py".to_string(),
    ];
    let verdict = ignored.verification();
    assert!(verdict.is_complete(), "{verdict:?}");

    // Without a recorded enabled set, gitignored source still never refuses.
    let mut unknown = complete_no_findings()?;
    unknown.ignored_working_tree_source_paths = vec!["src/gen.rs".to_string()];
    let verdict = unknown.verification();
    assert!(verdict.is_complete(), "{verdict:?}");
    Ok(())
}

#[test]
fn untracked_source_refuses_only_in_a_language_enabled_for_the_run() -> Result<(), String> {
    let rust_only = || with_enabled_languages(complete_no_findings()?, vec![LanguageId::Rust]);

    // An untracked file in an enabled language is the agent's unstaged
    // new file: completion refuses.
    let mut enabled = rust_only()?;
    enabled.untracked_working_tree_source_paths =
        vec!["scratch.py".to_string(), "src/new.rs".to_string()];
    assert_eq!(
        enabled.verification().refusals,
        vec![UntrackedSourceExcluded]
    );

    // Untracked files only in disabled languages would not be analyzed
    // even if staged: they do not block completion.
    let mut disabled = rust_only()?;
    disabled.untracked_working_tree_source_paths = vec![
        "scratch.py".to_string(),
        "tools/build.mjs".to_string(),
        "script.pl".to_string(),
    ];
    let verdict = disabled.verification();
    assert!(verdict.is_complete(), "{verdict:?}");

    // The same Python file refuses once Python is enabled.
    let mut python = with_enabled_languages(
        complete_no_findings()?,
        vec![LanguageId::Rust, LanguageId::Python],
    )?;
    python.untracked_working_tree_source_paths = vec!["scratch.py".to_string()];
    assert_eq!(
        python.verification().refusals,
        vec![UntrackedSourceExcluded]
    );

    // Without a recorded enabled set the verdict fails closed.
    let mut unknown = complete_no_findings()?;
    unknown.untracked_working_tree_source_paths = vec!["scratch.py".to_string()];
    assert_eq!(
        unknown.verification().refusals,
        vec![UntrackedSourceExcluded]
    );
    Ok(())
}

#[test]
fn outcome_kinds_refuse_by_kind_and_every_reason_is_named_in_order() -> Result<(), String> {
    assert_eq!(
        check_output_with(Vec::new()).verification().refusals,
        vec![OutcomeMissing]
    );
    let mut empty = complete_no_findings()?;
    if let Some(outcome) = empty.analysis_outcome.as_mut() {
        outcome.kind = AnalysisOutcomeKind::NoChangedLines;
    }
    assert_eq!(empty.verification().refusals, vec![NoBehaviorInScope]);
    let mut failed = complete_no_findings()?;
    if let Some(outcome) = failed.analysis_outcome.as_mut() {
        outcome.kind = AnalysisOutcomeKind::AnalysisFailed;
    }
    assert_eq!(failed.verification().refusals, vec![AnalysisIncomplete]);

    let mut all = complete_no_findings()?;
    all.unanalyzed_working_tree = true;
    all.untracked_working_tree_source_paths = vec!["src/new.rs".to_string()];
    all.ignored_working_tree_source_paths = vec!["src/gen.rs".to_string()];
    all.no_scope_provided = true;
    let verdict = all.verification();
    assert!(!verdict.is_complete());
    assert_eq!(
        verdict.refusals,
        vec![UnanalyzedWorkingTree, UntrackedSourceExcluded, NoScope]
    );
    Ok(())
}

/// A complete-with-findings run over `findings`, with the full summary
/// counts reconciled to the list.
fn complete_with(findings: Vec<crate::domain::Finding>) -> Result<CheckOutput, String> {
    let mut output = complete_no_findings()?;
    if let Some(outcome) = output.analysis_outcome.as_mut() {
        outcome.kind = AnalysisOutcomeKind::CompleteWithFindings;
    }
    output.summary.findings = findings.len();
    output.summary.exposed = findings
        .iter()
        .filter(|finding| finding.class == ExposureClass::Exposed)
        .count();
    output.findings = findings;
    Ok(output)
}

fn finding(id: &str, class: ExposureClass, strength: OracleStrength) -> Finding {
    let mut finding = sample_finding("src/lib.rs", 10);
    finding.id = id.to_string();
    finding.class = class;
    finding.probe.owner = Some(crate::domain::SymbolId("crate::f".to_string()));
    for test in &mut finding.related_tests {
        test.oracle_strength = strength.clone();
        test.relation_reason = Some(RelationReason::DirectOwnerCall);
        test.oracle = Some("assert_eq!(f(1), 2);".to_string());
        test.name = format!("test_{id}");
    }
    finding
}

/// The #14821 repro 1 shape: gaps closed, three exposed findings, and
/// only analyzer limits left, each pinned by a strong owner-bound test.
fn limits_only() -> Vec<Finding> {
    vec![
        finding("a", ExposureClass::Exposed, OracleStrength::Strong),
        finding("b", ExposureClass::StaticUnknown, OracleStrength::Strong),
        finding("c", ExposureClass::InfectionUnknown, OracleStrength::Strong),
        finding("d", ExposureClass::StaticUnknown, OracleStrength::Strong),
    ]
}

/// `limits_only` with finding `b`'s one row examined-only (its
/// assertion matched nothing in the change) and named `name`.
fn examined_only(name: &str) -> Vec<Finding> {
    let mut findings = limits_only();
    let row = &mut findings[1].related_tests[0];
    row.role = crate::domain::RelatedTestRole::ExaminedOnly;
    row.oracle_strength = OracleStrength::None;
    row.miss = Some(crate::domain::RelatedTestMiss::AssertionNotObserving);
    row.name = name.to_string();
    findings
}

#[test]
fn analyzer_limits_alone_complete_with_limits_and_stay_disclosed() -> Result<(), String> {
    let verdict = complete_with(limits_only())?.verification();
    assert!(!verdict.is_complete(), "strict completion stays strict");
    assert_eq!(verdict.refusals, vec![UnexposedFindingsRemain]);
    assert_eq!(
        verdict.closable_limits,
        Some(vec![
            (ExposureClass::InfectionUnknown, 1),
            (ExposureClass::StaticUnknown, 2),
        ])
    );

    // The repro 1 static_unknown shape: the only reaching row is
    // examined-only (its assertion matched nothing in this change), but
    // the same test pins another finding of the run exactly.
    assert!(
        complete_with(examined_only("test_c"))?
            .verification()
            .closable_limits
            .is_some()
    );
    // An exposed finding's exact test vouches too.
    assert!(
        complete_with(examined_only("test_a"))?
            .verification()
            .closable_limits
            .is_some()
    );

    // propagation_unknown is a limit like the other two.
    let mut propagation = limits_only();
    propagation[3].class = ExposureClass::PropagationUnknown;
    assert_eq!(
        complete_with(propagation)?.verification().closable_limits,
        Some(vec![
            (ExposureClass::InfectionUnknown, 1),
            (ExposureClass::PropagationUnknown, 1),
            (ExposureClass::StaticUnknown, 1),
        ])
    );

    // A weak test related only by proximity is not bound to the owner.
    let mut nearby = limits_only();
    let mut weak_nearby = nearby[1].related_tests[0].clone();
    weak_nearby.oracle_strength = OracleStrength::Smoke;
    weak_nearby.relation_reason = Some(RelationReason::SameTestFile);
    nearby[1].related_tests.push(weak_nearby);
    assert!(
        complete_with(nearby)?
            .verification()
            .closable_limits
            .is_some()
    );
    Ok(())
}

#[test]
fn a_removed_lines_static_unknown_twin_beside_its_exposed_replacement_is_a_limit()
-> Result<(), String> {
    // #15274 repro 6: `self.bal += n;` replaced by `self.bal += n.max(0);`.
    // The replacement (`a`) reads exposed; the removed line keeps a
    // base-side static_unknown twin at the same owner, file and line,
    // whose reaching row the producer could not grade.
    let twin_of = |findings: &mut Vec<Finding>| {
        let mut twin = finding(
            "twin",
            ExposureClass::StaticUnknown,
            OracleStrength::Unknown,
        );
        twin.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
        twin.related_tests[0].name = "test_a".to_string();
        findings.truncate(1);
        findings.push(twin);
    };
    let mut findings = limits_only();
    twin_of(&mut findings);
    assert_eq!(
        complete_with(findings)?.verification().closable_limits,
        Some(vec![(ExposureClass::StaticUnknown, 1)])
    );
    let refuses = |findings: Vec<Finding>| -> Result<(), String> {
        let verdict = complete_with(findings)?.verification();
        assert_eq!(verdict.closable_limits, None, "{verdict:?}");
        Ok(())
    };
    // No exposed replacement at that line: the base-side twin stays work.
    let mut unpaired = limits_only();
    twin_of(&mut unpaired);
    unpaired[1].probe.location.line += 1;
    refuses(unpaired)?;
    let mut weak_replacement = limits_only();
    twin_of(&mut weak_replacement);
    weak_replacement[0].class = ExposureClass::WeaklyExposed;
    refuses(weak_replacement)?;
    // Only the static_unknown catch-all, and only a base-deleted one.
    let mut other_class = limits_only();
    twin_of(&mut other_class);
    other_class[1].class = ExposureClass::InfectionUnknown;
    refuses(other_class)?;
    let mut moved = limits_only();
    twin_of(&mut moved);
    moved[1].source_currentness = crate::domain::SourceCurrentness::MovedOrRenamed;
    refuses(moved)?;
    // An ungraded row still needs the same-owner exact voucher.
    let mut unvouched = limits_only();
    twin_of(&mut unvouched);
    unvouched[1].related_tests[0].name = "test_z".to_string();
    refuses(unvouched)?;
    Ok(())
}

/// #15320: a computed-arm-input limit is a `weakly_exposed` finding with a
/// named limit, and a `weakly_exposed` class is never an analyzer limit no
/// test can close: it keeps the refusal and never reads `complete_with_limits`.
#[test]
fn a_computed_arm_input_limit_never_completes_with_limits() -> Result<(), String> {
    let mut findings = limits_only();
    findings.push(finding(
        "arm",
        ExposureClass::WeaklyExposed,
        OracleStrength::Strong,
    ));
    let arm = findings.len() - 1;
    findings[arm].static_limit_kind = Some(crate::domain::StaticLimitKind::RustComputedArmInput);
    let verdict = complete_with(findings)?.verification();
    assert!(!verdict.is_complete());
    assert_eq!(verdict.refusals, vec![UnexposedFindingsRemain]);
    assert_eq!(verdict.closable_limits, None, "{verdict:?}");

    // Alone, with nothing else to complete beside it, the result is the same.
    let mut alone = vec![finding(
        "arm",
        ExposureClass::WeaklyExposed,
        OracleStrength::Strong,
    )];
    alone[0].static_limit_kind = Some(crate::domain::StaticLimitKind::RustComputedArmInput);
    let verdict = complete_with(alone)?.verification();
    assert_eq!(verdict.refusals, vec![UnexposedFindingsRemain]);
    assert_eq!(verdict.closable_limits, None, "{verdict:?}");
    Ok(())
}

#[test]
fn any_test_closable_finding_keeps_the_refusal() -> Result<(), String> {
    let refuses = |findings: Vec<Finding>| -> Result<(), String> {
        let verdict = complete_with(findings)?.verification();
        assert_eq!(verdict.refusals, vec![UnexposedFindingsRemain]);
        assert_eq!(verdict.closable_limits, None, "{verdict:?}");
        Ok(())
    };
    // A real gap, an uncalled owner and a weak finding behind a named
    // limit are test-side work.
    for class in [
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
        ExposureClass::NoStaticPath,
    ] {
        let mut findings = limits_only();
        findings.push(finding("gap", class, OracleStrength::Strong));
        refuses(findings)?;
    }
    let mut named_limit = limits_only();
    named_limit[1].class = ExposureClass::WeaklyExposed;
    named_limit[1].static_limit_kind =
        Some(crate::domain::StaticLimitKind::RustTransitiveReachUnresolved);
    refuses(named_limit)?;

    // A smoke-only (#14820) or weak owner-bound related test can still be
    // strengthened, even when one strong test also relates.
    for strength in [OracleStrength::Smoke, OracleStrength::Weak] {
        let mut smoke = limits_only();
        smoke[2].related_tests[0].oracle_strength = strength.clone();
        refuses(smoke)?;
        let mut mixed = limits_only();
        let mut weak = mixed[2].related_tests[0].clone();
        weak.oracle_strength = strength;
        mixed[2].related_tests.push(weak);
        refuses(mixed)?;
        // A weak row with no recorded relation counts as bound.
        let mut unknown_relation = limits_only();
        let mut unrelated = unknown_relation[3].related_tests[0].clone();
        unrelated.oracle_strength = OracleStrength::Weak;
        unrelated.relation_reason = None;
        unknown_relation[3].related_tests.push(unrelated);
        refuses(unknown_relation)?;
    }

    // No test reaches the limit, only a proximity or name relation does,
    // or the reaching test asserts nothing: no positive evidence.
    let mut bare = limits_only();
    bare[1].related_tests.clear();
    refuses(bare)?;
    for reason in [
        RelationReason::SameTestFile,
        RelationReason::OwnerNamedTest,
        RelationReason::AssertionTargetAffinity,
    ] {
        let mut unbound = limits_only();
        unbound[1].related_tests[0].relation_reason = Some(reason);
        refuses(unbound)?;
    }
    let mut no_relation = limits_only();
    no_relation[1].related_tests[0].relation_reason = None;
    refuses(no_relation)?;
    // An examined-only row of a test that pins nothing exactly anywhere
    // in the run: its oracle text is only the test's first assertion,
    // which may be a smoke `assert!(r.is_ok())` (#14821 review).
    let mut examined_alone = limits_only();
    {
        let row = &mut examined_alone[1].related_tests[0];
        row.role = crate::domain::RelatedTestRole::ExaminedOnly;
        row.oracle_strength = OracleStrength::None;
        row.miss = Some(crate::domain::RelatedTestMiss::AssertionNotObserving);
        row.oracle = Some("assert!(r.is_ok());".to_string());
    }
    refuses(examined_alone)?;
    // The vouching test must reach its own finding's owner.
    let mut far = limits_only();
    {
        let row = &mut far[1].related_tests[0];
        row.role = crate::domain::RelatedTestRole::ExaminedOnly;
        row.oracle_strength = OracleStrength::None;
        row.miss = Some(crate::domain::RelatedTestMiss::AssertionNotObserving);
        row.name = "test_c".to_string();
    }
    far[2].related_tests[0].relation_reason = Some(RelationReason::OwnerNamedTest);
    refuses(far)?;
    // A test that pins another function exactly never vouches for an
    // unasserted call to this one (#14821 second review).
    let mut other_owner = examined_only("test_c");
    other_owner[2].probe.owner = Some(crate::domain::SymbolId("crate::g".to_string()));
    refuses(other_owner)?;
    // The vouching test must be the same test: a same-named test at
    // another start line (another inline module) is a different test.
    let mut namesake = examined_only("test_c");
    namesake[1].related_tests[0].line += 100;
    refuses(namesake)?;
    // A base-side or preview finding cannot vouch for a current limit:
    // the exposed finding `a` is the only voucher for `test_a`.
    let mut stale_voucher = examined_only("test_a");
    stale_voucher[0].source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    refuses(stale_voucher)?;
    let mut preview_voucher = examined_only("test_a");
    preview_voucher[0].language_status = Some(crate::domain::LanguageStatus::Preview);
    refuses(preview_voucher)?;
    // Related-test rows packed away past the bounded list might hide a
    // weak assertion: no completion.
    let mut packed = limits_only();
    packed[1].related_tests_matched_total = Some(9);
    refuses(packed)?;
    let mut all_kept = limits_only();
    all_kept[1].related_tests_matched_total = Some(1);
    assert!(
        complete_with(all_kept)?
            .verification()
            .closable_limits
            .is_some()
    );
    // A limit with no owner has nothing to bind a vouching test to.
    let mut ownerless = examined_only("test_c");
    ownerless[1].probe.owner = None;
    refuses(ownerless)?;
    // Contributing rows that pin nothing: an unmatched or refused
    // assertion (`none` strength) is not exact evidence.
    for miss in [
        crate::domain::RelatedTestMiss::AssertionNotObserving,
        crate::domain::RelatedTestMiss::AssertionNotCredited,
    ] {
        let mut unpinned = limits_only();
        unpinned[1].related_tests[0].oracle_strength = OracleStrength::None;
        unpinned[1].related_tests[0].miss = Some(miss);
        refuses(unpinned)?;
    }
    let mut calls_only = limits_only();
    calls_only[1].related_tests[0].oracle_strength = OracleStrength::None;
    calls_only[1].related_tests[0].oracle = Some(String::new());
    refuses(calls_only)?;
    let mut no_assertion = limits_only();
    no_assertion[1].related_tests[0].oracle_strength = OracleStrength::None;
    no_assertion[1].related_tests[0].miss = Some(crate::domain::RelatedTestMiss::NoAssertion);
    refuses(no_assertion)?;
    // An examined-only weak row is outside the decision set: no veto.
    let mut examined_weak = limits_only();
    let mut examined = examined_weak[1].related_tests[0].clone();
    examined.role = crate::domain::RelatedTestRole::ExaminedOnly;
    examined.oracle_strength = OracleStrength::Smoke;
    examined_weak[1].related_tests.push(examined);
    assert!(
        complete_with(examined_weak)?
            .verification()
            .closable_limits
            .is_some()
    );

    // Preview-language and base-side evidence never completes. The
    // base-side finding sits on its own line: at `a`'s owner, file and
    // line it would be the removed-line twin of an exposed replacement,
    // which #15274 repro 6 admits as a limit (tested above).
    let mut preview = limits_only();
    preview[1].language_status = Some(crate::domain::LanguageStatus::Preview);
    refuses(preview)?;
    let mut stale = limits_only();
    stale[1].source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    stale[1].probe.location.line += 1;
    refuses(stale)?;

    // A withheld unexposed finding: a policy cannot legitimize a gap.
    let mut withheld = complete_with(limits_only())?;
    withheld.owner_opt_outs = vec![crate::analysis::owner_opt_out::OwnerOptOut {
        finding_id: "b".to_string(),
        owner: "f".to_string(),
        reason: crate::analysis::owner_opt_out::OwnerOptOutReason::MutantsSkip,
        scope: crate::analysis::owner_opt_out::OwnerOptOutScope::Fn,
        scope_label: String::new(),
    }];
    assert_eq!(withheld.verification().closable_limits, None);

    // A withheld voucher vouches for nothing: with the exposed finding
    // that holds the exact row opted out, the limit's examined-only row
    // has no test behind it, and the run refuses. The refusal is
    // overdetermined: the count checks refuse a withheld exposed finding
    // as well, so this case does not depend on the withheld filter of the
    // exact rows (a removal control on that filter left every test green).
    let mut withheld_voucher = complete_with(examined_only("test_a"))?;
    withheld_voucher.owner_opt_outs = vec![crate::analysis::owner_opt_out::OwnerOptOut {
        finding_id: "a".to_string(),
        owner: "f".to_string(),
        reason: crate::analysis::owner_opt_out::OwnerOptOutReason::MutantsSkip,
        scope: crate::analysis::owner_opt_out::OwnerOptOutScope::Fn,
        scope_label: String::new(),
    }];
    assert_eq!(withheld_voucher.verification().closable_limits, None);

    // Counts that do not reconcile with the full summary refuse.
    let mut drift = complete_with(limits_only())?;
    drift.summary.findings += 1;
    assert_eq!(drift.verification().closable_limits, None);
    Ok(())
}

#[test]
fn limits_never_complete_beside_another_refusal() -> Result<(), String> {
    let mut stale = complete_with(limits_only())?;
    stale.unanalyzed_working_tree = true;
    assert_eq!(stale.verification().closable_limits, None);
    let mut partial = complete_with(limits_only())?;
    if let Some(outcome) = partial.analysis_outcome.as_mut() {
        outcome.kind = AnalysisOutcomeKind::AnalysisFailed;
    }
    assert_eq!(partial.verification().closable_limits, None);
    let mut missing = complete_with(limits_only())?;
    missing.analysis_outcome = None;
    assert_eq!(missing.verification().closable_limits, None);
    let mut unscoped = complete_with(limits_only())?;
    unscoped.no_scope_provided = true;
    assert_eq!(unscoped.verification().closable_limits, None);
    // All exposed is strict completion, not completion with limits.
    let exposed = complete_with(vec![finding(
        "a",
        ExposureClass::Exposed,
        OracleStrength::Strong,
    )])?
    .verification();
    assert!(exposed.is_complete());
    assert_eq!(exposed.closable_limits, None);
    Ok(())
}

/// #20302: one `infection_unknown` limit on `crate::f` at line 20, pinned
/// exactly by `tests/sample.rs:10`, in a run whose diff added the listed
/// `(file, lines)`.
fn one_limit_with_diff(added: &[(&str, &[usize])]) -> Result<CheckOutput, String> {
    let mut limit = finding("b", ExposureClass::InfectionUnknown, OracleStrength::Strong);
    limit.probe.location.line = 20;
    let mut output = complete_with(vec![limit])?;
    let mut index = crate::analysis_outcome::ChangedLineIndex::default();
    for (file, lines) in added {
        index.record((*file).to_string(), lines.iter().copied());
    }
    if let Some(outcome) = output.analysis_outcome.as_mut() {
        outcome.changed_lines = Some(index);
    }
    Ok(output)
}

fn awaiting_ids(output: &CheckOutput) -> Vec<&str> {
    output
        .limits_awaiting_a_test()
        .into_iter()
        .map(|finding| finding.id.as_str())
        .collect()
}

#[test]
fn a_limit_finishes_only_through_a_test_the_diff_adds() -> Result<(), String> {
    // The exact test was there before the change: listed as work.
    let predating = one_limit_with_diff(&[("src/lib.rs", &[20])])?;
    assert_eq!(predating.verification().closable_limits, None);
    assert_eq!(awaiting_ids(&predating), ["b"]);

    // An edit elsewhere in the test file is not this test being added.
    let edited_nearby = one_limit_with_diff(&[("src/lib.rs", &[20]), ("tests/sample.rs", &[11])])?;
    assert_eq!(edited_nearby.verification().closable_limits, None);
    assert_eq!(awaiting_ids(&edited_nearby), ["b"]);

    // The diff adds the test's first line: the loop may finish.
    let added = one_limit_with_diff(&[("src/lib.rs", &[20]), ("tests/sample.rs", &[10])])?;
    assert_eq!(
        added.verification().closable_limits,
        Some(vec![(ExposureClass::InfectionUnknown, 1)])
    );
    assert!(awaiting_ids(&added).is_empty());

    // Rows packed past the bounded list do not refuse an added exact test,
    // and still refuse one that predates the diff when nothing is known.
    let mut packed = one_limit_with_diff(&[("src/lib.rs", &[20]), ("tests/sample.rs", &[10])])?;
    packed.findings[0].related_tests_matched_total = Some(9);
    assert!(packed.verification().closable_limits.is_some());
    packed
        .analysis_outcome
        .as_mut()
        .ok_or("fixture must carry an analysis outcome")?
        .changed_lines = None;
    assert_eq!(packed.verification().closable_limits, None);

    // An added test that only smoke-checks spends the round and refuses.
    let mut smoke = one_limit_with_diff(&[("src/lib.rs", &[20]), ("tests/sample.rs", &[10])])?;
    smoke.findings[0].related_tests[0].oracle_strength = OracleStrength::Smoke;
    assert_eq!(smoke.verification().closable_limits, None);
    assert!(awaiting_ids(&smoke).is_empty());
    Ok(())
}

#[test]
fn the_added_test_rule_leaves_other_limits_on_the_diff_blind_rule() -> Result<(), String> {
    // No changed-line index: nothing is known, so nothing awaits and the
    // older exact test still vouches.
    let mut blind = one_limit_with_diff(&[])?;
    blind
        .analysis_outcome
        .as_mut()
        .ok_or("fixture must carry an analysis outcome")?
        .changed_lines = None;
    assert!(blind.verification().closable_limits.is_some());
    assert!(awaiting_ids(&blind).is_empty());

    // A named static limit says tests cannot settle it: never asked for.
    let mut named = one_limit_with_diff(&[("src/lib.rs", &[20])])?;
    named.findings[0].static_limit_kind =
        Some(crate::domain::StaticLimitKind::RustTransitiveReachUnresolved);
    assert!(named.verification().closable_limits.is_some());
    assert!(awaiting_ids(&named).is_empty());

    // A module-level owner has no function for a test to call.
    let mut ownerless = one_limit_with_diff(&[("src/lib.rs", &[20])])?;
    ownerless.findings[0].probe.owner = None;
    assert!(awaiting_ids(&ownerless).is_empty());

    // Another finding reads `exposed` on the same line: a test notices it.
    let mut sibling = one_limit_with_diff(&[("src/lib.rs", &[20])])?;
    let mut exposed = finding("a", ExposureClass::Exposed, OracleStrength::Strong);
    exposed.probe.location.line = 20;
    sibling.findings.push(exposed);
    sibling.summary.findings = 2;
    sibling.summary.exposed = 1;
    assert_eq!(
        sibling.verification().closable_limits,
        Some(vec![(ExposureClass::InfectionUnknown, 1)])
    );
    assert!(awaiting_ids(&sibling).is_empty());

    // A preview-language limit is advisory and never listed here.
    let mut preview = one_limit_with_diff(&[("src/lib.rs", &[20])])?;
    preview.findings[0].language_status = Some(crate::domain::LanguageStatus::Preview);
    assert!(awaiting_ids(&preview).is_empty());
    Ok(())
}

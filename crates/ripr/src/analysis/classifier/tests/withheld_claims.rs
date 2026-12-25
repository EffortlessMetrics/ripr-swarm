//! A finding that says "no test reaches this" is rewritten when ripr cannot
//! know that. Each part of the old claim must go, and each part that has
//! evidence of its own must stay.
use super::*;

type Rewrite = fn(&mut Finding, &RustIndex);

const RULED_OUT: &str = "No test reaches the changed owner, so no test can activate it";
const OWN_EVIDENCE: &str = "The related tests carry no assertion";
const NO_TESTS: &str = "No tests were found, so activation/infection cannot be estimated";
const NO_REACHABLE_PATH: &str = "No statically reachable test path was found for the owner";
const NO_PATH_LINE: &str = "reach no: No static test path found for the changed owner";

fn proc_macro(finding: &mut Finding, index: &RustIndex) {
    withhold_proc_macro_no_path_as_unknown(finding, index);
}

fn property_macro(finding: &mut Finding, _: &RustIndex) {
    withhold_property_macro_no_path_as_unknown(finding);
}

fn unindexed_tests(finding: &mut Finding, _: &RustIndex) {
    withhold_unindexed_test_reach_as_unknown(finding, "changed files only");
}

const EVERY_REWRITE: [(&str, Rewrite); 3] = [
    ("proc macro", proc_macro),
    ("property macro", property_macro),
    ("unindexed tests", unindexed_tests),
];

/// An index over a workspace on disk, which goes when this does: a manifest is
/// read again at every question.
struct Workspace {
    index: RustIndex,
    root: PathBuf,
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A `no_static_path` finding in the library of a proc-macro package, as the
/// classifier gives it, with its index.
fn unreached() -> Result<(Finding, Workspace), String> {
    let root = crate::analysis::facts::drop_in::temp_workspace(
        "withheld-claims",
        &[("Cargo.toml", PROC_MACRO_MANIFEST)],
    )?;
    let mut index = uncalled_owner_index("");
    index.member_crates = crate::analysis::facts::member_crates::MemberCrates::new(&root);
    let probe = fragile_fee_probe(ProbeFamily::Predicate, "fragile_fee");
    let mut finding = classify_probe(&probe, &index, true, None);
    let library = index
        .member_crates
        .is_proc_macro_library_file(&probe.location.file);
    let workspace = Workspace { index, root };
    if finding.class != ExposureClass::NoStaticPath || !library {
        return Err(format!("premise: {:?}, {library}", finding.class));
    }
    // No limit is named yet, and no test supplies an oracle.
    finding.static_limit_kind = None;
    finding.related_tests.clear();
    Ok((finding, workspace))
}

fn stage(state: StageState, summary: &str) -> StageEvidence {
    StageEvidence::new(state, Confidence::High, summary)
}

/// The finding after `rewrite`, with `summary` in `state` at both reveal
/// stages before it and as an evidence line.
fn with_reveal(
    rewrite: Rewrite,
    state: StageState,
    (observe, discriminate): (&str, &str),
) -> Result<Finding, String> {
    let (mut finding, workspace) = unreached()?;
    finding.ripr.reveal.observe = stage(state.clone(), observe);
    finding.ripr.reveal.discriminate = stage(state, discriminate);
    finding.evidence = vec![observe.to_string(), discriminate.to_string()];
    rewrite(&mut finding, &workspace.index);
    Ok(finding)
}

#[test]
fn only_a_stage_that_rests_on_missing_reach_becomes_unknown() -> Result<(), String> {
    for (name, rewrite) in EVERY_REWRITE {
        let ruled_out = (
            NO_REACHABLE_TEST_OBSERVE_SUMMARY,
            NO_REACHABLE_TEST_DISCRIMINATE_SUMMARY,
        );
        let finding = with_reveal(rewrite, StageState::No, ruled_out)?;
        let reveal = &finding.ripr.reveal;
        assert_eq!(reveal.observe.state, StageState::Unknown, "{name}");
        assert_eq!(reveal.discriminate.state, StageState::Unknown, "{name}");
        for line in [ruled_out.0, ruled_out.1] {
            assert!(
                !finding.evidence.iter().any(|kept| kept == line),
                "{name}: {:?}",
                finding.evidence
            );
        }
        // The same words on a stage that is not `no` are not this claim.
        let finding = with_reveal(rewrite, StageState::Weak, ruled_out)?;
        let reveal = &finding.ripr.reveal;
        assert_eq!(reveal.observe.state, StageState::Weak, "{name}");
        assert_eq!(reveal.discriminate.state, StageState::Weak, "{name}");
        // A `no` with a reason of its own stands, with its evidence line.
        let finding = with_reveal(rewrite, StageState::No, (OWN_EVIDENCE, OWN_EVIDENCE))?;
        let reveal = &finding.ripr.reveal;
        assert_eq!(reveal.observe.summary, OWN_EVIDENCE, "{name}");
        assert_eq!(reveal.discriminate.summary, OWN_EVIDENCE, "{name}");
        assert!(
            finding.evidence.iter().any(|line| line == OWN_EVIDENCE),
            "{name}: {:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn an_activation_that_rests_on_missing_reach_becomes_unknown() -> Result<(), String> {
    let infected = |rewrite: Rewrite, state: StageState, summary: &str| {
        let (mut finding, workspace) = unreached()?;
        finding.ripr.infect = stage(state, summary);
        finding.evidence = vec![summary.to_string()];
        rewrite(&mut finding, &workspace.index);
        Ok::<_, String>(finding)
    };
    for (name, rewrite) in [EVERY_REWRITE[0], EVERY_REWRITE[2]] {
        for summary in [NO_TESTS, NO_REACHABLE_PATH] {
            let finding = infected(rewrite, StageState::Unknown, summary)?;
            assert!(
                finding.ripr.infect.summary.starts_with("Not established:"),
                "{name}: {:?}",
                finding.ripr.infect
            );
            assert!(
                !finding.evidence.iter().any(|line| line == summary),
                "{name}: {:?}",
                finding.evidence
            );
        }
        let finding = infected(rewrite, StageState::No, OWN_EVIDENCE)?;
        assert_eq!(finding.ripr.infect.summary, OWN_EVIDENCE, "{name}");
        assert!(finding.evidence.iter().any(|line| line == OWN_EVIDENCE));
    }
    let finding = infected(proc_macro, StageState::No, RULED_OUT)?;
    assert_eq!(finding.ripr.infect.state, StageState::Unknown);
    assert!(!finding.evidence.iter().any(|line| line == RULED_OUT));
    Ok(())
}

#[test]
fn the_absent_test_wording_goes_and_other_evidence_stays() -> Result<(), String> {
    for (name, rewrite) in EVERY_REWRITE {
        let (mut finding, workspace) = unreached()?;
        let unreferenced = format!("fragile_fee: {}", crate::domain::UNREFERENCED_IN_WORKSPACE);
        finding.evidence = vec![
            NO_PATH_LINE.to_string(),
            unreferenced.clone(),
            "a line of its own".to_string(),
        ];
        rewrite(&mut finding, &workspace.index);
        let has = |text: &str| finding.evidence.iter().any(|line| line == text);
        assert!(!has(NO_PATH_LINE), "{name}: {:?}", finding.evidence);
        assert!(has("a line of its own"), "{name}: {:?}", finding.evidence);
        // Files that were not read may hold the reference; a search that read
        // every file still says that the name is used nowhere.
        assert_eq!(
            has(&unreferenced),
            name == "unindexed tests",
            "{name}: {:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn each_rewrite_leaves_one_reason_and_keeps_unrelated_ones() -> Result<(), String> {
    for ((name, rewrite), own, dropped) in [
        (
            EVERY_REWRITE[0],
            StopReason::StaticProbeUnknown,
            [
                StopReason::TransitiveReachUnresolved,
                StopReason::MacroReachUnresolved,
            ],
        ),
        (
            EVERY_REWRITE[1],
            StopReason::MacroReachUnresolved,
            [
                StopReason::StaticProbeUnknown,
                StopReason::StaticProbeUnknown,
            ],
        ),
        (
            EVERY_REWRITE[2],
            StopReason::TransitiveReachUnresolved,
            [
                StopReason::StaticProbeUnknown,
                StopReason::MacroReachUnresolved,
            ],
        ),
    ] {
        for already_named in [false, true] {
            let (mut finding, workspace) = unreached()?;
            finding.stop_reasons = vec![StopReason::HelperIdentityUnresolved];
            finding.stop_reasons.extend(dropped.clone());
            if already_named {
                finding.stop_reasons.push(own.clone());
            }
            rewrite(&mut finding, &workspace.index);
            assert_eq!(
                finding.stop_reasons,
                [StopReason::HelperIdentityUnresolved, own.clone()],
                "{name}: already named: {already_named}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_listed_test_loses_only_the_missing_call_note() -> Result<(), String> {
    for (name, rewrite) in EVERY_REWRITE {
        for (miss, kept) in [
            (Some(RelatedTestMiss::NoCallPath), None),
            (
                Some(RelatedTestMiss::MissingInput),
                Some(RelatedTestMiss::MissingInput),
            ),
        ] {
            let index = uncalled_owner_index("");
            let probe = fragile_fee_probe(ProbeFamily::Predicate, "fragile_fee");
            let listed = classify_probe(&probe, &index, true, None).related_tests;
            assert!(!listed.is_empty(), "premise: a test is listed");
            let (mut finding, workspace) = unreached()?;
            finding.related_tests = listed;
            for test in &mut finding.related_tests {
                test.miss = miss;
                test.role = RelatedTestRole::ExaminedOnly;
            }
            rewrite(&mut finding, &workspace.index);
            assert_ne!(finding.class, ExposureClass::NoStaticPath, "{name}");
            assert!(
                finding.related_tests.iter().all(|test| test.miss == kept),
                "{name}: {:?}",
                finding.related_tests
            );
        }
    }
    Ok(())
}

#[test]
fn a_proc_macro_limit_is_described_once() -> Result<(), String> {
    for (named, described) in [
        (None, true),
        (Some(StaticLimitKind::RustTransitiveReachUnresolved), false),
    ] {
        let (mut finding, workspace) = unreached()?;
        finding.static_limit_kind = named;
        proc_macro(&mut finding, &workspace.index);
        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        assert_eq!(
            finding
                .evidence
                .iter()
                .any(|line| line.starts_with(LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX)),
            described,
            "{named:?}: {:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn a_name_clash_lists_each_definition_once_up_to_a_limit() {
    let index = |functions: Vec<FunctionSummary>| {
        RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions,
            ..Default::default()
        })
    };
    let at = |file: &str, name: &str, line: usize| FunctionSummary {
        start_line: line,
        ..function(file, name)
    };
    assert_eq!(
        definition_sites(&index(vec![at("a.rs", "other", 1)]), "kb"),
        ""
    );
    let clash = index(vec![
        at("b.rs", "kb", 2),
        at("a.rs", "r#kb", 10),
        at("a.rs", "kb", 9),
        at("a.rs", "kb", 9),
        at("a.rs", "other", 1),
    ]);
    assert_eq!(
        definition_sites(&clash, "kb"),
        " (defined at a.rs:9, a.rs:10, b.rs:2)"
    );
    let lines = |count: usize| {
        let functions = (1..=count).map(|line| at("a.rs", "kb", line)).collect();
        definition_sites(&index(functions), "kb")
    };
    let five = " (defined at a.rs:1, a.rs:2, a.rs:3, a.rs:4, a.rs:5";
    assert_eq!(lines(5), format!("{five})"));
    assert_eq!(lines(7), format!("{five}, and 2 more)"));
}

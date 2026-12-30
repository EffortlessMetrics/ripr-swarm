#![cfg(not(ripr_lib_test_skip = "app"))]
use super::{
    FindingSelection, ScopeCompleteness, location_miss_hint, location_selector_needs_syntax_hint,
    locator_paths_match, normalize_locator_path, select_finding, selector_matches_file_line,
};
use crate::domain::{
    ActivationEvidence, DeltaKind, ExposureClass, Finding, FindingCanonicalGap, Probe, ProbeFamily,
    ProbeId, RevealEvidence, RiprEvidence, SourceLocation, StageEvidence, SymbolId,
};
use std::collections::BTreeMap;

fn stage() -> StageEvidence {
    StageEvidence::new(
        crate::domain::StageState::Yes,
        crate::domain::Confidence::Medium,
        "selector test",
    )
}

fn finding(id: &str, line: usize, gap: Option<&str>) -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: id.to_string(),
        canonical_gap: gap.map(|gap_id| FindingCanonicalGap {
            id: gap_id.to_string(),
            language: "rust".to_string(),
            file: "src/lib.rs".to_string(),
            owner: "add".to_string(),
            behavior_kind: "predicate".to_string(),
            probe_kind: "predicate".to_string(),
            normalized_discriminator: "x".to_string(),
        }),
        probe: Probe {
            before_condition: None,
            id: ProbeId(id.to_string()),
            location: SourceLocation::new("src/lib.rs", line, 1),
            owner: Some(SymbolId("crate::add".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: None,
            expression: "x > 0".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: stage(),
            infect: stage(),
            propagate: stage(),
            reveal: RevealEvidence {
                observe: stage(),
                discriminate: stage(),
            },
        },
        confidence: 0.5,
        evidence: vec![],
        missing: vec![],
        flow_sinks: vec![],
        activation: ActivationEvidence::default(),
        stop_reasons: vec![],
        related_tests_matched_total: None,
        related_tests: vec![],
        recommended_next_step: None,
        language: None,
        language_status: None,
        owner_kind: None,
        static_limit_kind: None,
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
        base_line: None,
        base_file: None,
    }
}

#[test]
fn unique_probe_and_gap_and_location_selectors_resolve_one_finding() {
    let findings = vec![
        finding("probe:src_lib.rs:predicate:aaaa", 3, Some("gap:rust:one")),
        finding("probe:src_lib.rs:predicate:bbbb", 9, Some("gap:rust:two")),
    ];
    for (selector, expected) in [
        ("probe:src_lib.rs:predicate:aaaa", 0usize),
        ("gap:rust:one", 0),
        ("src/lib.rs:9", 1),
    ] {
        assert!(
            matches!(
                select_finding(&findings, selector),
                FindingSelection::Unique(selected) if selected.id == findings[expected].id
            ),
            "unique selector {selector} must resolve exactly its finding"
        );
    }
}

/// #8166 residual: a seam ID resolves back to the one finding bound to
/// that seam; a seam naming no finding in the set, and a seam-shaped ID
/// naming no seam, stay `NoMatch`.
#[test]
fn seam_id_selector_resolves_through_the_seam_binding() {
    use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
    use crate::analysis::test_grip_evidence::TestGripEvidence;
    use crate::analysis::{ClassifiedSeam, canonical_gap::canonical_gap_identity};
    use crate::domain::{Confidence, StageState};

    let seam = RepoSeam::new(
        "src/lib.rs",
        "src/lib.rs::add",
        SeamKind::PredicateBoundary,
        30,
        3,
        "x > 0",
        RequiredDiscriminator::BoundaryValue {
            description: "x > 0".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let stage = |state: StageState| StageEvidence::new(state, Confidence::Medium, "t");
    let entry = ClassifiedSeam {
        evidence: TestGripEvidence {
            seam_id: seam.id().clone(),
            related_tests: Vec::new(),
            reach: stage(StageState::Yes),
            unresolved_reach_limit: None,
            activate: stage(StageState::Yes),
            propagate: stage(StageState::Yes),
            observe: stage(StageState::Yes),
            discriminate: stage(StageState::Weak),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            new_test_target: None,
            statically_contradicted_related_tests: 0,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        seam,
        class: crate::analysis::seams::SeamGripClass::WeaklyGripped,
    };
    let seam_id = entry.seam.id().as_str().to_string();
    let identity = canonical_gap_identity(&entry);
    assert!(identity.is_some(), "eligible seam must have a gap identity");
    let Some(identity) = identity else {
        return;
    };
    let mut bound = finding("probe:src_lib.rs:predicate:aaaa", 3, None);
    bound.canonical_gap = Some(crate::domain::FindingCanonicalGap {
        id: identity.id.clone(),
        language: "rust".to_string(),
        file: "src/lib.rs".to_string(),
        owner: entry.seam.owner().to_string(),
        behavior_kind: "predicate".to_string(),
        probe_kind: "predicate".to_string(),
        normalized_discriminator: "x".to_string(),
    });
    let findings = vec![bound];
    let classified = [entry];
    assert!(
        matches!(
            super::select_finding_for_seam(&findings, &classified, &seam_id),
            FindingSelection::Unique(selected) if selected.id == findings[0].id
        ),
        "the seam ID must resolve to its bound finding"
    );
    // Stale for this diff: the seam exists, no finding binds to it.
    assert!(matches!(
        super::select_finding_for_seam(&[], &classified, &seam_id),
        FindingSelection::NoMatch
    ));
    // No such seam at all.
    assert!(matches!(
        super::select_finding_for_seam(&findings, &classified, "0123456789abcdef"),
        FindingSelection::NoMatch
    ));
    assert!(super::is_seam_id_selector("0123456789abcdef"));
    assert!(!super::is_seam_id_selector(
        "probe:src_lib.rs:predicate:aaaa"
    ));
}

/// #8688: the seam-derived hash-form canonical gap ID (`gap:<16hex>`)
/// that `ripr rerun --json` and repo-exposure JSON carry resolves
/// through the seam binding to the same finding the seam ID resolves
/// to; a hash no seam carries stays `NoMatch`, and the producer form
/// `ripr check` prints is not mistaken for the hash shape.
#[test]
fn gap_hash_selector_resolves_through_the_seam_binding() {
    use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
    use crate::analysis::test_grip_evidence::TestGripEvidence;
    use crate::analysis::{ClassifiedSeam, canonical_gap::canonical_gap_identity};
    use crate::domain::{Confidence, StageState};

    let seam = RepoSeam::new(
        "src/lib.rs",
        "src/lib.rs::add",
        SeamKind::PredicateBoundary,
        30,
        3,
        "x > 0",
        RequiredDiscriminator::BoundaryValue {
            description: "x > 0".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let stage = |state: StageState| StageEvidence::new(state, Confidence::Medium, "t");
    let entry = ClassifiedSeam {
        evidence: TestGripEvidence {
            seam_id: seam.id().clone(),
            related_tests: Vec::new(),
            reach: stage(StageState::Yes),
            unresolved_reach_limit: None,
            activate: stage(StageState::Yes),
            propagate: stage(StageState::Yes),
            observe: stage(StageState::Yes),
            discriminate: stage(StageState::Weak),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            new_test_target: None,
            statically_contradicted_related_tests: 0,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        seam,
        class: crate::analysis::seams::SeamGripClass::WeaklyGripped,
    };
    let identity = canonical_gap_identity(&entry);
    assert!(identity.is_some(), "eligible seam must have a gap identity");
    let Some(identity) = identity else {
        return;
    };
    assert!(
        super::is_gap_hash_selector(&identity.id),
        "the minted id is the hash form: {}",
        identity.id
    );
    assert!(!super::is_gap_hash_selector(
        "gap:rust:src/lib.rs:add:predicate_boundary:predicate:x==y"
    ));
    assert!(!super::is_gap_hash_selector("gap:rust"));
    assert!(!super::is_gap_hash_selector("0123456789abcdef"));
    let mut bound = finding("probe:src_lib.rs:predicate:aaaa", 3, None);
    bound.canonical_gap = Some(crate::domain::FindingCanonicalGap {
        id: identity.id.clone(),
        language: "rust".to_string(),
        file: "src/lib.rs".to_string(),
        owner: entry.seam.owner().to_string(),
        behavior_kind: "predicate".to_string(),
        probe_kind: "predicate".to_string(),
        normalized_discriminator: "x".to_string(),
    });
    let findings = vec![bound];
    let classified = [entry];
    assert!(
        matches!(
            super::select_finding_for_gap_hash(&findings, &classified, &identity.id),
            FindingSelection::Unique(selected) if selected.id == findings[0].id
        ),
        "the hash-form gap ID must resolve to its bound finding"
    );
    // A hash no seam carries names nothing (clean miss is established).
    assert!(matches!(
        super::select_finding_for_gap_hash(&findings, &classified, "gap:0000000000000000"),
        FindingSelection::NoMatch
    ));
}

/// #14384: a location miss names where the findings are instead of
/// only pointing at a separate listing run.
#[test]
fn location_miss_hint_names_lines_files_and_the_column_form() {
    let findings = vec![
        finding("probe:a", 3, None),
        finding("probe:b", 3, None),
        finding("probe:c", 9, None),
    ];
    assert_eq!(
        location_miss_hint(
            &findings,
            std::path::Path::new(""),
            "src/lib.rs:9999",
            ScopeCompleteness::Complete
        )
        .as_deref(),
        Some(" Findings in src/lib.rs are on lines 3, 9; select one as src/lib.rs:9.")
    );
    assert_eq!(
        location_miss_hint(
            &findings,
            std::path::Path::new(""),
            "./src\\lib.rs:1:2",
            ScopeCompleteness::Complete
        )
        .as_deref(),
        Some(
            " Findings in src/lib.rs are on lines 3, 9; select one as src/lib.rs:9. Selectors are file:line; drop the column."
        )
    );
    assert_eq!(
        location_miss_hint(
            &findings,
            std::path::Path::new(""),
            "nofile.rs:1",
            ScopeCompleteness::Complete
        )
        .as_deref(),
        Some(" No finding in this scope is in \"nofile.rs\"; findings are in src/lib.rs.")
    );
    assert_eq!(
        location_miss_hint(
            &[],
            std::path::Path::new(""),
            "src/lib.rs:1",
            ScopeCompleteness::Complete
        )
        .as_deref(),
        Some(" This scope has no findings, so no location can match.")
    );
    // A suffix that matches several files never mixes their lines: the
    // first file's lines are listed and the rest are counted.
    let mut other = finding("probe:d", 2, None);
    other.probe.location = SourceLocation::new("crates/b/src/lib.rs", 2, 1);
    let mut third = finding("probe:e", 7, None);
    third.probe.location = SourceLocation::new("crates/a/src/lib.rs", 7, 1);
    let spread = vec![finding("probe:a", 3, None), other, third];
    assert_eq!(
        location_miss_hint(
            &spread,
            std::path::Path::new(""),
            "lib.rs:99",
            ScopeCompleteness::Complete
        )
        .as_deref(),
        Some(
            " Findings in crates/a/src/lib.rs are on line 7; select one as crates/a/src/lib.rs:7. 2 other files matching that path also have findings."
        )
    );
    assert_eq!(
        location_miss_hint(
            &spread,
            std::path::Path::new(""),
            "src/lib.rs:99",
            ScopeCompleteness::Complete
        )
        .as_deref(),
        Some(
            " Findings in src/lib.rs are on line 3; select one as src/lib.rs:3. 2 other files matching that path also have findings."
        )
    );
    // A fresh run stores absolute paths; the hint shows them
    // root-relative, which the suffix match resolves.
    let mut absolute = finding("probe:f", 4, None);
    absolute.probe.location = SourceLocation::new("/work/repo/src/lib.rs", 4, 1);
    assert_eq!(
        location_miss_hint(
            &[absolute],
            std::path::Path::new("/work/repo"),
            "src/lib.rs:1",
            ScopeCompleteness::Complete
        )
        .as_deref(),
        Some(" Findings in src/lib.rs are on line 4; select one as src/lib.rs:4.")
    );
    // #14406: an incomplete fresh run never reads as an all-clear for
    // an empty scope or a file with no reported finding.
    assert_eq!(
        location_miss_hint(
            &[],
            std::path::Path::new(""),
            "src/lib.rs:1",
            ScopeCompleteness::Incomplete
        )
        .as_deref(),
        Some(
            " No findings were reported in this scope. Analysis of this scope was incomplete, so a finding there may be missing."
        )
    );
    assert_eq!(
        location_miss_hint(
            &findings,
            std::path::Path::new(""),
            "nofile.rs:1:4",
            ScopeCompleteness::Incomplete
        )
        .as_deref(),
        Some(
            " No finding was reported in \"nofile.rs\"; findings are in src/lib.rs. Analysis of this scope was incomplete, so a finding there may be missing. Selectors are file:line; drop the column."
        )
    );
    // An incompleteness the message already stated keeps the
    // "reported" wording but is not repeated.
    assert_eq!(
        location_miss_hint(
            &findings,
            std::path::Path::new(""),
            "nofile.rs:1",
            ScopeCompleteness::IncompleteDisclosed
        )
        .as_deref(),
        Some(" No finding was reported in \"nofile.rs\"; findings are in src/lib.rs.")
    );
    // #14440: a replayed artifact's completeness is unrecorded, so its
    // empty-scope and other-file wording never reads as an all-clear.
    assert_eq!(
        location_miss_hint(
            &findings,
            std::path::Path::new(""),
            "nofile.rs:1",
            ScopeCompleteness::Unrecorded
        )
        .as_deref(),
        Some(
            " No finding was reported in \"nofile.rs\"; findings are in src/lib.rs. The artifact does not record whether its run was complete, so a finding there may be missing."
        )
    );
    assert_eq!(
        location_miss_hint(
            &[],
            std::path::Path::new(""),
            "src/lib.rs:1",
            ScopeCompleteness::Unrecorded
        )
        .as_deref(),
        Some(
            " No findings were reported in this scope. The artifact does not record whether its run was complete, so a finding there may be missing."
        )
    );
    // A file with findings lists them the same way either way.
    assert_eq!(
        location_miss_hint(
            &findings,
            std::path::Path::new(""),
            "src/lib.rs:9999",
            ScopeCompleteness::Incomplete
        ),
        location_miss_hint(
            &findings,
            std::path::Path::new(""),
            "src/lib.rs:9999",
            ScopeCompleteness::Complete
        )
    );
    // #14416: a selector differing only in letter case is told so and
    // pointed at the correctly cased file; resolution stays exact.
    assert_eq!(
        location_miss_hint(
            &findings,
            std::path::Path::new(""),
            "SRC/Lib.rs:9999",
            ScopeCompleteness::Complete
        )
        .as_deref(),
        Some(
            " Paths match case-sensitively. Findings in src/lib.rs are on lines 3, 9; select one as src/lib.rs:9."
        )
    );
    assert!(matches!(
        select_finding(&findings, "SRC/Lib.rs:9"),
        FindingSelection::NoMatch
    ));
    assert!(matches!(
        select_finding(&findings, "src/lib.rs:9"),
        FindingSelection::Unique(_)
    ));
    // An exact-case file wins over a case-folded one, with no case note.
    let mut upper = finding("probe:u", 5, None);
    upper.probe.location = SourceLocation::new("SRC/Lib.rs", 5, 1);
    let mixed = vec![finding("probe:a", 3, None), upper];
    assert_eq!(
        location_miss_hint(
            &mixed,
            std::path::Path::new(""),
            "SRC/Lib.rs:9999",
            ScopeCompleteness::Complete
        )
        .as_deref(),
        Some(" Findings in SRC/Lib.rs are on line 5; select one as SRC/Lib.rs:5.")
    );
    // Several case-folded files: one is listed and the rest counted;
    // the column note applies, and the incomplete flag adds nothing in
    // the file-match branch, as for exact-case matches.
    assert_eq!(
        location_miss_hint(
            &mixed,
            std::path::Path::new(""),
            "src/LIB.rs:9:1",
            ScopeCompleteness::Incomplete
        )
        .as_deref(),
        Some(
            " Paths match case-sensitively. Findings in SRC/Lib.rs are on line 5; select one as SRC/Lib.rs:5. 1 other file matching that path ignoring case also has findings. Selectors are file:line; drop the column."
        )
    );
    // A Windows verbatim finding path under a plain-drive root is shown
    // root-relative, like every other rendered location.
    #[cfg(windows)]
    {
        let drive = "F:";
        let root = std::path::PathBuf::from(format!(r"{drive}\repo"));
        let mut verbatim = finding("probe:w", 8, None);
        verbatim.probe.location =
            SourceLocation::new(format!(r"\\?\{drive}\repo\src\lib.rs"), 8, 1);
        assert_eq!(
            location_miss_hint(
                &[verbatim],
                &root,
                "src/lib.rs:99",
                ScopeCompleteness::Complete
            )
            .as_deref(),
            Some(" Findings in src/lib.rs are on line 8; select one as src/lib.rs:8.")
        );
    }
    // Line 3 holds two findings, so `src/lib.rs:3` would refuse as
    // ambiguous; the suggestion is the line that resolves uniquely.
    assert!(matches!(
        select_finding(&findings, "src/lib.rs:3"),
        FindingSelection::Ambiguous(_)
    ));
    assert!(matches!(
        select_finding(&findings, "src/lib.rs:9"),
        FindingSelection::Unique(_)
    ));
    // When every line is shared, no location selector is suggested.
    let shared = vec![finding("probe:a", 3, None), finding("probe:b", 3, None)];
    assert_eq!(
        location_miss_hint(
            &shared,
            std::path::Path::new(""),
            "src/lib.rs:9999",
            ScopeCompleteness::Complete
        )
        .as_deref(),
        Some(
            " Findings in src/lib.rs are on line 3; every listed line holds several findings, so select one by its probe id."
        )
    );
    // Not location-shaped: ids and bare words get no location hint.
    for selector in [
        "probe:missing",
        "probe:src/lib.rs:3",
        "gap:rust:x",
        "nocolon",
        "src/lib.rs:abc",
        // Path guard boundaries: no `/` or `.`, and an empty file part.
        "rust:12",
        ":12",
        "./:12",
    ] {
        assert_eq!(
            location_miss_hint(
                &findings,
                std::path::Path::new(""),
                selector,
                ScopeCompleteness::Complete
            ),
            None,
            "{selector}"
        );
    }
}

#[test]
fn unmatched_selector_is_no_match() {
    let findings = vec![finding("probe:src_lib.rs:predicate:aaaa", 3, None)];
    assert!(matches!(
        select_finding(&findings, "0123456789abcdef"),
        FindingSelection::NoMatch
    ));
    assert!(matches!(
        select_finding(&findings, "src/lib.rs:99"),
        FindingSelection::NoMatch
    ));
}

#[test]
fn shared_location_and_shared_gap_are_ambiguous_never_first() {
    let findings = vec![
        finding(
            "probe:src_lib.rs:predicate:aaaa",
            3,
            Some("gap:rust:shared"),
        ),
        finding(
            "probe:src_lib.rs:predicate:bbbb",
            3,
            Some("gap:rust:shared"),
        ),
    ];
    for selector in ["src/lib.rs:3", "gap:rust:shared"] {
        assert!(
            matches!(
                select_finding(&findings, selector),
                FindingSelection::Ambiguous(candidates) if candidates.len() == 2
            ),
            "shared selector {selector} must refuse as ambiguous"
        );
    }
}

#[test]
fn ambiguous_message_bounds_the_candidate_list() {
    let findings: Vec<Finding> = (0..10)
        .map(|index| finding(&format!("probe:src_lib.rs:predicate:{index:04}"), 3, None))
        .collect();
    assert!(
        matches!(
            select_finding(&findings, "src/lib.rs:3"),
            FindingSelection::Ambiguous(candidates) if candidates.len() == 10
        ),
        "ten findings at one location must be ambiguous"
    );
    let FindingSelection::Ambiguous(candidates) = select_finding(&findings, "src/lib.rs:3") else {
        return;
    };
    let message = crate::app::explain::ambiguous_finding_match(
        "src/lib.rs:3",
        &candidates,
        "ripr check --json",
    );
    assert!(message.contains("matched 10 findings"), "{message}");
    assert!(message.contains("(and 2 more)"), "{message}");
}

// Stored form mirrors real `check` output: a `.\` prefix and forward slashes.
const STORED: &str = ".\\crates/ripr/examples/sample/src/lib.rs";

#[test]
fn exact_internal_path_still_matches() {
    // Backward compatible: the verbatim stored string keeps working.
    assert!(selector_matches_file_line(
        STORED,
        8,
        ".\\crates/ripr/examples/sample/src/lib.rs:8"
    ));
}

#[test]
fn natural_full_path_matches() {
    assert!(selector_matches_file_line(
        STORED,
        8,
        "crates/ripr/examples/sample/src/lib.rs:8"
    ));
}

#[test]
fn natural_suffix_matches() {
    assert!(selector_matches_file_line(STORED, 8, "src/lib.rs:8"));
}

#[test]
fn pasted_windows_separators_match() {
    assert!(selector_matches_file_line(
        STORED,
        8,
        "crates\\ripr\\examples\\sample\\src\\lib.rs:8"
    ));
}

#[test]
fn line_must_match() {
    assert!(!selector_matches_file_line(STORED, 8, "src/lib.rs:9"));
    assert!(selector_matches_file_line(STORED, 8, "src/lib.rs:8"));
}

#[test]
fn unrelated_file_does_not_match() {
    assert!(!selector_matches_file_line(STORED, 8, "src/other.rs:8"));
}

#[test]
fn malformed_selector_does_not_match() {
    // No line component.
    assert!(!selector_matches_file_line(STORED, 8, "src/lib.rs"));
    // Empty file component.
    assert!(!selector_matches_file_line(STORED, 8, ":8"));
}

#[test]
fn malformed_location_misses_get_syntax_guidance_without_classifying_ids() {
    for selector in [
        ":::",
        ":12",
        "src/lib.rs",
        "src/lib.rs:abc",
        "lib.rs:0",
        "src\\lib.rs:+2",
        "src/lib.rs:02",
    ] {
        assert!(location_selector_needs_syntax_hint(selector), "{selector}");
    }
    for selector in [
        "src/lib.rs:12",
        "lib.rs:12",
        "repo\\lib.rs:12",
        "path:with:colon.rs:12",
        "probe:src/lib.rs:predicate:missing",
        "repo-probe:src_lib.rs:error_path:3bf8c64c",
        "repo-probe:src_lib.rs:error_path:3bf8c64c.2",
        "missing-finding-id",
    ] {
        assert!(!location_selector_needs_syntax_hint(selector), "{selector}");
    }
}

#[test]
fn normalize_strips_prefix_and_separators() {
    assert_eq!(normalize_locator_path(".\\a/b/c.rs"), "a/b/c.rs");
    assert_eq!(normalize_locator_path("./a/b/c.rs"), "a/b/c.rs");
    assert_eq!(normalize_locator_path("a\\b\\c.rs"), "a/b/c.rs");
    assert_eq!(normalize_locator_path("a/b/c.rs/"), "a/b/c.rs");
}

#[test]
fn a_plain_unc_location_selects_a_finding_stored_under_a_verbatim_unc_path() {
    // #15921: the stored text is the verbatim spelling; the selector is
    // what `output::path` prints for it and what a user types.
    const STORED: &str = r"\\?\UNC\server\share\repo\src\lib.rs";
    // The verdict line's Windows rendering of the stored path, through
    // the real renderer, so the copy-and-paste round trip is exercised on
    // every host (the verdict line itself only folds on Windows).
    let printed = crate::output::path::human_path_text(STORED, true);
    // Fixture check: the printed location is the plain share path.
    assert_eq!(printed, "//server/share/repo/src/lib.rs");
    let printed_selector = format!("{printed}:7");
    for selector in [
        printed_selector.as_str(),
        r"\\server\share\repo\src\lib.rs:7",
        r"\\?\UNC\server\share\repo\src\lib.rs:7",
        "src/lib.rs:7",
    ] {
        assert!(
            selector_matches_file_line(STORED, 7, selector),
            "{selector}"
        );
    }
    // The UNC equivalence holds with the operands reversed.
    assert!(selector_matches_file_line(
        "//server/share/repo/src/lib.rs",
        7,
        r"\\?\UNC\server\share\repo\src\lib.rs:7"
    ));
    // Another server, share or line is still a miss.
    for selector in [
        "//other/share/repo/src/lib.rs:7",
        "//server/other/repo/src/lib.rs:7",
        "//server/share/repo/src/lib.rs:8",
    ] {
        assert!(
            !selector_matches_file_line(STORED, 7, selector),
            "{selector}"
        );
    }
}

#[test]
fn the_unc_fold_leaves_the_existing_path_rules_unchanged() {
    // Normalization itself does not fold a verbatim root.
    assert_eq!(
        normalize_locator_path(r"\\?\UNC\server\share\a.rs"),
        "//?/UNC/server/share/a.rs"
    );
    // A lowercase `unc` verbatim root still equals its plain spelling.
    assert!(locator_paths_match(
        r"\\?\unc\server\share\a.rs",
        "//server/share/a.rs"
    ));
    // A folded drive selector must not become a suffix of an unrelated
    // relative path that happens to contain the drive spelling. The drive
    // letter is spliced in so the source holds no local path.
    let drive = 'C';
    assert!(!locator_paths_match(
        &format!("mirror/{drive}:/repo/src/lib.rs"),
        &format!("//?/{drive}:/repo/src/lib.rs")
    ));
    // The drive form keeps matching its plain spelling as a suffix.
    assert!(locator_paths_match(
        &format!("//?/{drive}:/repo/src/lib.rs"),
        &format!("{drive}:/repo/src/lib.rs")
    ));
    // A relative path ending in the verbatim UNC text keeps its suffix
    // match.
    assert!(locator_paths_match(
        "//?/UNC/server/share/repo/src/lib.rs",
        "?/UNC/server/share/repo/src/lib.rs"
    ));
    // The fold is exact equality: a plain share path that is only a
    // suffix of the folded text does not match.
    assert!(!locator_paths_match(
        "//?/UNC/server/share/repo/src/lib.rs",
        "/share/repo/src/lib.rs"
    ));
    // The equivalence needs a complete UNC root: a verbatim UNC path with
    // no share, or whose "server" is a device marker, does not fold.
    assert!(!locator_paths_match("//?/UNC/tmp", "//tmp"));
    assert!(!locator_paths_match("//?/UNC/server/", "//server/"));
    assert!(!locator_paths_match("//?/UNC//share/a.rs", "///share/a.rs"));
    assert!(!locator_paths_match(
        "//?/UNC/?/Volume{1234}/a.rs",
        "//?/Volume{1234}/a.rs"
    ));
    assert!(!locator_paths_match("//?/UNC/./pipe/name", "//./pipe/name"));
    // A complete root folds; a different share on it does not match.
    assert!(locator_paths_match(
        "//?/UNC/server/share",
        "//server/share"
    ));
    assert!(!locator_paths_match(
        "//?/UNC/server/share/a.rs",
        "//server/other/a.rs"
    ));
    // Other verbatim forms keep their spelling and match byte for byte.
    assert!(locator_paths_match(
        r"\\?\Volume{1234}\a.rs",
        "//?/Volume{1234}/a.rs"
    ));
    // Plain Unix and relative paths are untouched.
    assert_eq!(
        normalize_locator_path("/srv/repo/src/lib.rs"),
        "/srv/repo/src/lib.rs"
    );
    assert_eq!(normalize_locator_path("src/lib.rs"), "src/lib.rs");
}

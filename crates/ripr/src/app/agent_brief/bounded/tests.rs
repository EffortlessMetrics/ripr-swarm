#![cfg(not(ripr_lib_test_skip = "app"))]
use super::super::tests::classified;
use super::*;

#[test]
fn shared_named_ids_cover_every_observed_seam_including_unretained_ones() -> Result<(), String> {
    let config = crate::config::tests_only_parse("[severity.seams]\nweakly_gripped = \"off\"\n")?;
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/changed.rs")]);
    let mut sink =
        BoundedAgentBrief::new(&working_set, 10, AgentBriefPolicy::from_config(&config))?;
    // Both seams are omitted by policy (nothing retained), yet the two
    // same-expression seams of one owner still share their bare ids.
    for (ordinal, line) in [(0, 1), (1, 7)] {
        sink.observe(
            ordinal,
            classified(
                "src/changed.rs",
                line,
                "src/changed.rs::a",
                "n > 0",
                SeamGripClass::WeaklyGripped,
            ),
        )?;
    }
    sink.observe(
        2,
        classified(
            "src/changed.rs",
            9,
            "src/changed.rs::b",
            "n > 0",
            SeamGripClass::WeaklyGripped,
        ),
    )?;
    assert_eq!(sink.candidates.len(), 0);
    let shared = sink.shared_named_ids();
    assert!(!shared.is_empty());
    let lone = crate::analysis::canonical_gap::seam_nameable_ids(&classified(
        "src/changed.rs",
        9,
        "src/changed.rs::b",
        "n > 0",
        SeamGripClass::WeaklyGripped,
    ));
    assert!(!lone.is_empty());
    assert!(lone.iter().all(|id| !shared.contains(id)));
    Ok(())
}

#[test]
fn observed_seams_counts_every_classified_seam_not_only_retained_ones() -> Result<(), String> {
    let config = crate::config::tests_only_parse("[severity.seams]\nweakly_gripped = \"off\"\n")?;
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/changed.rs")]);
    let mut sink =
        BoundedAgentBrief::new(&working_set, 10, AgentBriefPolicy::from_config(&config))?;
    assert_eq!(sink.observed_seams(), 0);
    let omitted = classified(
        "src/changed.rs",
        1,
        "changed::a",
        "n > 0",
        SeamGripClass::WeaklyGripped,
    );
    sink.observe(0, omitted)?;
    assert_eq!(sink.observed_seams(), 1);
    assert_eq!(sink.candidates.len(), 0);
    Ok(())
}

#[test]
fn late_hidden_scope_match_discards_fallback_and_counter_overflow_refuses() -> Result<(), String> {
    let config = RiprConfig::default();
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/changed.rs")]);
    let fallback = classified(
        "src/other.rs",
        1,
        "other::a",
        "n > 0",
        SeamGripClass::WeaklyGripped,
    );
    let hidden = classified(
        "src/changed.rs",
        1,
        "changed::a",
        "n > 0",
        SeamGripClass::StronglyGripped,
    );
    let mut sink =
        BoundedAgentBrief::new(&working_set, 10, AgentBriefPolicy::from_config(&config))?;
    sink.observe(1, fallback)?;
    assert_eq!(sink.candidates.len(), 1);
    sink.observe(0, hidden.clone())?;
    let selection = sink.selection()?;
    assert_eq!(selection.returned, 0);
    assert_eq!(selection.warnings.len(), 1);
    assert!(!selection.warnings[0].contains("fallback"));
    sink.omission_counts[0].count = usize::MAX;
    assert_eq!(
        sink.record_omission(2, &hidden, sink.omission_counts[0].kind)
            .err()
            .as_deref(),
        Some("streamed review omission count overflow")
    );
    sink.visible_candidates = usize::MAX;
    let visible = classified(
        "src/changed.rs",
        3,
        "changed::b",
        "n > 1",
        SeamGripClass::WeaklyGripped,
    );
    assert_eq!(
        sink.observe(3, visible).err().as_deref(),
        Some("streamed review candidate count overflow")
    );
    Ok(())
}

#[test]
fn bounded_counts_every_policy_omission_and_keeps_unmatched_hunk_seam() -> Result<(), String> {
    let config = crate::config::tests_only_parse("[severity.seams]\nweakly_gripped = \"off\"\n")?;
    let working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/changed.rs")]);
    let mut sink =
        BoundedAgentBrief::new(&working_set, 10, AgentBriefPolicy::from_config(&config))?;
    // More omissions than the named limit: named ones are subtracted
    // when rendering "more" warnings, but the total must still count all.
    let total = AGENT_BRIEF_MAX_NAMED_OMISSIONS + 3;
    for index in 0..total {
        sink.observe(
            index,
            classified(
                "src/changed.rs",
                10 + index,
                &format!("changed::off_{index}"),
                &format!("n > {index}"),
                SeamGripClass::WeaklyGripped,
            ),
        )?;
    }
    // A visible seam in the changed file that no hunk/owner matches is
    // retained via the same-file match, never silently skipped.
    sink.observe(
        total,
        classified(
            "src/changed.rs",
            500,
            "changed::visible",
            "n > 500",
            SeamGripClass::Ungripped,
        ),
    )?;
    // #18050: two strongly gripped seams (off by default) are counted
    // apart from the configured-off weak ones on the streaming path too.
    for (offset, line) in [(1, 600), (2, 601)] {
        sink.observe(
            total + offset,
            classified(
                "src/changed.rs",
                line,
                &format!("changed::strong_{line}"),
                &format!("n > {line}"),
                SeamGripClass::StronglyGripped,
            ),
        )?;
    }
    let selection = sink.selection()?;
    assert_eq!(selection.omitted_by_policy, total + 2);
    assert_eq!(selection.omitted_strongly_gripped, 2);
    assert_eq!(selection.omitted_static_limited, 0);
    assert_eq!(selection.returned, 1);
    assert_eq!(
        selection.top_seams[0].why_now.reason,
        AgentBriefWhyNowReason::SameFileSeam
    );
    Ok(())
}

/// Delegates to a real `BoundedAgentBrief` and records which seams reach
/// evidence. `narrow` false hides the second-stage filter, the baseline.
struct Recording<'a, 'b> {
    inner: &'b mut BoundedAgentBrief<'a>,
    narrow: bool,
    evaluated: Vec<String>,
}

impl crate::analysis::ScopedEvidenceConsumer for Recording<'_, '_> {
    fn in_first_stage(&self, seam: &RepoSeam) -> bool {
        self.inner.in_first_stage(seam)
    }
    fn observe(&mut self, ordinal: usize, entry: ClassifiedSeam) -> Result<(), String> {
        self.evaluated.push(format!(
            "{}::{}",
            entry.seam.file().display(),
            entry.seam.owner()
        ));
        self.inner.observe(ordinal, entry)
    }
    fn first_stage_sufficient(&self) -> bool {
        self.inner.first_stage_sufficient()
    }
    fn retained_payloads(&self) -> usize {
        self.inner.retained_payloads()
    }
    fn second_stage_scope(&self) -> Option<crate::analysis::SecondStageScope<'_>> {
        if self.narrow {
            self.inner.second_stage_scope()
        } else {
            None
        }
    }
}

const LIB_PLAIN: &str = "pub fn eligible(n: i32) -> bool { n >= 10 }\n";
const LIB_WITH_TEST: &str = "pub fn eligible(n: i32) -> bool { n >= 10 }\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn boundary() { assert!(eligible(10)); }\n}\n";
const CALLER: &str = "pub fn caller(n: i32) -> bool { if eligible(n) { n > 1 } else { n < 0 } }\n";

type FixtureRun = (Vec<String>, Vec<(String, String)>, Vec<String>);

/// Returns (evaluated seams, selected `(owner, why_now)`, warnings).
fn run_fixture(label: &str, lib: &str, narrow: bool) -> Result<FixtureRun, String> {
    run_fixture_at(label, lib, narrow, true)
}

/// `hit` false points the changed line and owner at nothing, so no
/// first-stage seam matches and every seam is a fallback.
fn run_fixture_at(label: &str, lib: &str, narrow: bool, hit: bool) -> Result<FixtureRun, String> {
    run_fixture_with(label, lib, narrow, hit, &[], None)
}

/// `extra_lines` adds changed lines in `src/lib.rs`; `edited_headers`
/// sets edit attribution (`None` leaves it unknown).
fn run_fixture_with(
    label: &str,
    lib: &str,
    narrow: bool,
    hit: bool,
    extra_lines: &[usize],
    edited_headers: Option<&[usize]>,
) -> Result<FixtureRun, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-bounded-{label}-{}-{narrow}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    for (name, text) in [
        ("src/lib.rs", format!("mod caller;\n{lib}")),
        ("src/caller.rs", CALLER.to_string()),
    ] {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| e.to_string())?;
    }
    let mut working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/lib.rs")]);
    let (line, owner) = if hit { (2, "eligible") } else { (90, "absent") };
    working_set.changed_lines = vec![AgentBriefLine::new("src/lib.rs", line)];
    working_set.changed_owners = vec![AgentBriefChangedOwner::new("src/lib.rs", line, owner)];
    working_set.changed_lines.extend(
        extra_lines
            .iter()
            .map(|extra| AgentBriefLine::new("src/lib.rs", *extra)),
    );
    working_set.edited_function_headers = edited_headers.map(|headers| {
        headers
            .iter()
            .map(|header| AgentBriefLine::new("src/lib.rs", *header))
            .collect()
    });
    let config = RiprConfig::default();
    let mut brief =
        BoundedAgentBrief::new(&working_set, 10, AgentBriefPolicy::from_config(&config))?;
    let mut recording = Recording {
        inner: &mut brief,
        narrow,
        evaluated: Vec::new(),
    };
    crate::analysis::inventory_diff_scoped_streamed_seams_at_with_config(
        &root,
        &config,
        &[PathBuf::from("src/lib.rs")],
        &["eligible".to_string()],
        &mut recording,
    )?;
    let evaluated = recording.evaluated;
    let selection = brief.selection()?;
    let selected = selection
        .top_seams
        .iter()
        .map(|item| {
            (
                item.seam.seam.owner().to_string(),
                format!("{:?}", item.why_now.reason),
            )
        })
        .collect();
    let warnings = selection.warnings.clone();
    let _ = std::fs::remove_dir_all(&root);
    Ok((evaluated, selected, warnings))
}

#[test]
fn unmatchable_caller_seam_is_not_evaluated_but_selection_is_unchanged() -> Result<(), String> {
    let (wide, wide_sel, wide_warn) = run_fixture("neg-wide", LIB_PLAIN, false)?;
    let (narrow, narrow_sel, narrow_warn) = run_fixture("neg-narrow", LIB_PLAIN, true)?;
    assert!(
        wide.iter().any(|id| id.contains("caller.rs")),
        "baseline must evaluate the caller-file seam: {wide:?}"
    );
    assert!(
        narrow.iter().any(|id| id.ends_with("::eligible")),
        "first-stage seam is still evaluated: {narrow:?}"
    );
    assert!(
        !narrow.iter().any(|id| id.contains("caller.rs")),
        "caller seam cannot match a non-fallback why-now: {narrow:?}"
    );
    assert!(narrow.len() < wide.len());
    assert!(!narrow_sel.is_empty());
    assert_eq!(wide_sel, narrow_sel);
    assert_eq!(wide_warn, narrow_warn);
    Ok(())
}

#[test]
fn caller_seam_stays_evaluated_when_a_working_set_file_holds_tests() -> Result<(), String> {
    let (wide, wide_sel, wide_warn) = run_fixture("pos-wide", LIB_WITH_TEST, false)?;
    let (narrow, narrow_sel, narrow_warn) = run_fixture("pos-narrow", LIB_WITH_TEST, true)?;
    assert!(
        narrow.iter().any(|id| id.contains("caller.rs")),
        "a related test in a working-set file keeps the related-test routes open: {narrow:?}"
    );
    assert_eq!(wide.len(), narrow.len());
    assert_eq!(wide_sel, narrow_sel);
    assert_eq!(wide_warn, narrow_warn);
    Ok(())
}

#[test]
fn predicate_keeps_changed_same_file_and_related_routes_only() {
    let mut working_set = AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/lib.rs")]);
    working_set.changed_lines = vec![AgentBriefLine::new("src/lib.rs", 2)];
    let scope = AgentBriefChangedScope::new(&working_set);
    let same_file = classified(
        "src/lib.rs",
        9,
        "lib::other",
        "n > 0",
        SeamGripClass::WeaklyGripped,
    );
    let caller = classified(
        "src/caller.rs",
        1,
        "caller::a",
        "n > 0",
        SeamGripClass::WeaklyGripped,
    );
    assert!(scope.can_match_non_fallback(&same_file.seam, false));
    assert!(!scope.can_match_non_fallback(&caller.seam, false));
    assert!(scope.can_match_non_fallback(&caller.seam, true));
    // Without edit attribution every test in a working-set file may
    // raise the file-level why-now; a test outside the working set only
    // through a changed line on its header or assertion window.
    assert!(!scope.knows_edited_tests());
    assert!(!scope.related_test_can_raise_why_now(Path::new("tests/other.rs"), 1));
    assert!(scope.related_test_can_raise_why_now(Path::new("./src/lib.rs"), 40));
}

#[test]
fn edited_test_attribution_limits_the_relation_pool_to_edited_tests() {
    let mut working_set = AgentBriefResolvedWorkingSet::base(
        "main",
        vec![
            AgentBriefLine::new("src/lib.rs", 2),
            AgentBriefLine::new("tests/t.rs", 30),
        ],
    )
    .with_edited_function_headers(Some(vec![
        AgentBriefLine::new("src/lib.rs", 1),
        AgentBriefLine::new("tests/t.rs", 10),
    ]));
    working_set
        .files
        .push(PathBuf::from("tests/listed_only.rs"));
    let scope = AgentBriefChangedScope::new(&working_set);
    assert!(scope.knows_edited_tests());
    // Edited test (its body holds a changed line), by header line.
    assert!(scope.related_test_can_raise_why_now(Path::new("tests/t.rs"), 10));
    // Untouched test in a changed test file: no route.
    assert!(!scope.related_test_can_raise_why_now(Path::new("tests/t.rs"), 50));
    // Changed line on the header, or inside the assertion window after
    // it, still admits the test (exact-line and assertion-near routes).
    assert!(scope.related_test_can_raise_why_now(Path::new("tests/t.rs"), 30));
    assert!(scope.related_test_can_raise_why_now(Path::new("tests/t.rs"), 18));
    assert!(!scope.related_test_can_raise_why_now(Path::new("tests/t.rs"), 17));
    // A working-set file with no changed lines keeps the file route open.
    assert!(scope.related_test_can_raise_why_now(Path::new("tests/listed_only.rs"), 99));
    assert!(!scope.related_test_can_raise_why_now(Path::new("tests/other.rs"), 10));
}

/// `src/lib.rs` (after the fixture's `mod caller;` line): `eligible` on
/// line 2, test `boundary` on line 7, test `via_caller` on line 9 with
/// its assertion on line 11, past the 12-line assertion window of
/// `boundary` only when the changed line is beyond line 19.
const LIB_WITH_CALLER_TEST: &str = "pub fn eligible(n: i32) -> bool { n >= 10 }\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn boundary() { assert!(eligible(10)); }\n    #[test]\n    fn via_caller() {\n        let n = 3;\n        assert!(crate::caller::caller(n));\n    }\n}\n";

#[test]
fn caller_seam_related_only_to_an_untouched_test_is_skipped() -> Result<(), String> {
    // The diff edits `eligible` only; `via_caller` (line 9) relates to the
    // caller seam but is untouched, so no related-test why-now can name
    // the caller seam and it is not evaluated.
    let headers: &[usize] = &[2];
    let (wide, wide_sel, wide_warn) = run_fixture_with(
        "ut-wide",
        LIB_WITH_CALLER_TEST,
        false,
        true,
        &[],
        Some(headers),
    )?;
    let (narrow, narrow_sel, narrow_warn) = run_fixture_with(
        "ut-narrow",
        LIB_WITH_CALLER_TEST,
        true,
        true,
        &[],
        Some(headers),
    )?;
    assert!(
        wide.iter().any(|id| id.contains("caller.rs")),
        "baseline must evaluate the caller-file seam: {wide:?}"
    );
    assert!(
        !narrow.iter().any(|id| id.contains("caller.rs")),
        "an untouched related test must not keep the caller seam: {narrow:?}"
    );
    assert!(
        narrow.iter().any(|id| id.ends_with("::eligible")),
        "first-stage seam is still evaluated: {narrow:?}"
    );
    assert_eq!(wide_sel, narrow_sel);
    assert_eq!(wide_warn, narrow_warn);
    Ok(())
}

/// `LIB_WITH_CALLER_TEST` with `boundary` (line 7) replaced by a test that
/// calls and asserts nothing the caller seam names.
const LIB_WITH_UNRELATED_EDITED_TEST: &str = "pub fn eligible(n: i32) -> bool { n >= 10 }\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn arithmetic() { assert_eq!(2 + 2, 4); }\n    #[test]\n    fn via_caller() {\n        let n = 3;\n        assert!(crate::caller::caller(n));\n    }\n}\n";

#[test]
fn caller_seam_related_only_to_a_test_outside_a_nonempty_pool_is_skipped() -> Result<(), String> {
    // The diff edits `eligible` (line 2) and the test `arithmetic` (line
    // 7), so the pool holds `arithmetic`. The caller seam relates to the
    // untouched `via_caller` (header 9, after every changed line), and to
    // `arithmetic` at most by proximity, so the relation lookup must
    // reject it and selection must not change.
    let headers: &[usize] = &[2, 7];
    let (wide, wide_sel, wide_warn) = run_fixture_with(
        "np-wide",
        LIB_WITH_UNRELATED_EDITED_TEST,
        false,
        true,
        &[7],
        Some(headers),
    )?;
    let (narrow, narrow_sel, narrow_warn) = run_fixture_with(
        "np-narrow",
        LIB_WITH_UNRELATED_EDITED_TEST,
        true,
        true,
        &[7],
        Some(headers),
    )?;
    assert!(
        wide.iter().any(|id| id.contains("caller.rs")),
        "baseline must evaluate the caller-file seam: {wide:?}"
    );
    assert!(
        !narrow.iter().any(|id| id.contains("caller.rs")),
        "a pool test the caller seam does not relate to must not keep it: {narrow:?}"
    );
    assert_eq!(wide_sel, narrow_sel);
    assert_eq!(wide_warn, narrow_warn);
    Ok(())
}

#[test]
fn caller_seam_related_to_an_edited_test_stays_evaluated() -> Result<(), String> {
    // The diff also edits line 10 inside `via_caller` (header line 9), so
    // the caller seam relates to an edited test and must be evaluated;
    // selection names it through the related-test why-now.
    let headers: &[usize] = &[2, 9];
    let (wide, wide_sel, wide_warn) = run_fixture_with(
        "et-wide",
        LIB_WITH_CALLER_TEST,
        false,
        true,
        &[10],
        Some(headers),
    )?;
    let (narrow, narrow_sel, narrow_warn) = run_fixture_with(
        "et-narrow",
        LIB_WITH_CALLER_TEST,
        true,
        true,
        &[10],
        Some(headers),
    )?;
    assert!(
        wide.iter().any(|id| id.contains("caller.rs")),
        "baseline must evaluate the caller-file seam: {wide:?}"
    );
    assert!(
        narrow.iter().any(|id| id.contains("caller.rs")),
        "a related edited test keeps the caller seam: {narrow:?}"
    );
    assert!(
        narrow_sel
            .iter()
            .any(|(owner, why)| owner.ends_with("caller") && why.contains("Related")),
        "the caller seam is selected through its edited related test: {narrow_sel:?}"
    );
    assert_eq!(wide_sel, narrow_sel);
    assert_eq!(wide_warn, narrow_warn);
    Ok(())
}

#[test]
fn without_a_first_stage_match_nothing_is_skipped() -> Result<(), String> {
    let (wide, wide_sel, wide_warn) = run_fixture_at("nm-wide", LIB_PLAIN, false, false)?;
    let (narrow, narrow_sel, narrow_warn) = run_fixture_at("nm-narrow", LIB_PLAIN, true, false)?;
    assert!(
        narrow.iter().any(|id| id.contains("caller.rs")),
        "with no scoped match every seam is a fallback and must be evaluated: {narrow:?}"
    );
    assert_eq!(wide, narrow);
    assert_eq!(wide_sel, narrow_sel);
    assert_eq!(wide_warn, narrow_warn);
    Ok(())
}

fn stage_seams() -> (ClassifiedSeam, ClassifiedSeam) {
    (
        classified(
            "src/changed.rs",
            10,
            "changed::edited",
            "n > 10",
            SeamGripClass::WeaklyGripped,
        ),
        classified(
            "src/changed.rs",
            500,
            "changed::neighbour",
            "n > 500",
            SeamGripClass::Ungripped,
        ),
    )
}

#[test]
fn a_stopped_second_stage_keeps_only_the_first_stage_head() -> Result<(), String> {
    // #12940: the changed-line seam comes from the first stage; the same-file
    // seam from a second stage that then ran out of budget.
    let config = crate::config::tests_only_parse("")?;
    let working_set =
        AgentBriefResolvedWorkingSet::base("main", vec![AgentBriefLine::new("src/changed.rs", 10)]);
    let run = |stop: bool| -> Result<(usize, Vec<AgentBriefWhyNowReason>, Vec<String>), String> {
        let mut sink =
            BoundedAgentBrief::new(&working_set, 10, AgentBriefPolicy::from_config(&config))?;
        let (edited, neighbour) = stage_seams();
        sink.observe(0, edited)?;
        crate::analysis::ScopedEvidenceConsumer::begin_second_stage(&mut sink);
        sink.observe(1, neighbour)?;
        if stop {
            crate::analysis::ScopedEvidenceConsumer::second_stage_stopped(&mut sink, 7);
            assert_eq!(sink.second_stage_stopped(), Some(7));
        } else {
            assert_eq!(sink.second_stage_stopped(), None);
        }
        let selection = sink.selection()?;
        Ok((
            selection.returned,
            selection
                .top_seams
                .iter()
                .map(|item| item.why_now.reason)
                .collect(),
            selection.warnings.clone(),
        ))
    };
    let (returned, reasons, _) = run(false)?;
    assert_eq!(returned, 2, "control: a finished stage keeps both");
    assert_eq!(
        reasons,
        vec![
            AgentBriefWhyNowReason::ChangedLineIntersectsSeam,
            AgentBriefWhyNowReason::SameFileSeam
        ]
    );
    let (returned, reasons, warnings) = run(true)?;
    assert_eq!(returned, 1);
    assert_eq!(
        reasons,
        vec![AgentBriefWhyNowReason::ChangedLineIntersectsSeam]
    );
    assert!(
        warnings
            .iter()
            .all(|warning| !warning.contains("omitted by the brief cap")),
        "{warnings:?}"
    );
    Ok(())
}

#[test]
fn a_stopped_second_stage_after_an_unmatched_first_stage_selects_nothing() -> Result<(), String> {
    // No first-stage seam matched, so nothing the run saw is a head of the
    // complete selection; the no-match warnings must not claim the whole
    // inventory was searched either.
    let config = crate::config::tests_only_parse("")?;
    let working_set =
        AgentBriefResolvedWorkingSet::base("main", vec![AgentBriefLine::new("src/changed.rs", 10)]);
    let mut sink =
        BoundedAgentBrief::new(&working_set, 10, AgentBriefPolicy::from_config(&config))?;
    crate::analysis::ScopedEvidenceConsumer::begin_second_stage(&mut sink);
    let (_, neighbour) = stage_seams();
    sink.observe(0, neighbour)?;
    crate::analysis::ScopedEvidenceConsumer::second_stage_stopped(&mut sink, 3);
    let selection = sink.selection()?;
    assert_eq!(selection.returned, 0);
    assert!(
        selection
            .warnings
            .iter()
            .all(|warning| !warning.contains("No seams matched")),
        "{:?}",
        selection.warnings
    );
    Ok(())
}

#[test]
fn a_second_stage_seam_never_evicts_a_first_stage_candidate_a_stop_restores() -> Result<(), String>
{
    // #12940 (Devin review on #17108): a first-stage seam can rank below a
    // second-stage one, for example a changed owner reached through a related
    // test. With one slot, the outranking second-stage seam must not evict it,
    // or a budget stop would restore nothing although the first stage had a
    // pick. Here the first stage holds the same-file seam and the second stage
    // the changed-line seam, which ranks ahead of it.
    let config = crate::config::tests_only_parse("")?;
    let working_set =
        AgentBriefResolvedWorkingSet::base("main", vec![AgentBriefLine::new("src/changed.rs", 10)]);
    let run = |stop: bool| -> Result<Vec<AgentBriefWhyNowReason>, String> {
        let mut sink =
            BoundedAgentBrief::new(&working_set, 1, AgentBriefPolicy::from_config(&config))?;
        let (edited, neighbour) = stage_seams();
        sink.observe(0, neighbour)?;
        crate::analysis::ScopedEvidenceConsumer::begin_second_stage(&mut sink);
        sink.observe(1, edited)?;
        if stop {
            crate::analysis::ScopedEvidenceConsumer::second_stage_stopped(&mut sink, 4);
        }
        let selection = sink.selection()?;
        Ok(selection
            .top_seams
            .iter()
            .map(|item| item.why_now.reason)
            .collect())
    };
    assert_eq!(
        run(false)?,
        vec![AgentBriefWhyNowReason::ChangedLineIntersectsSeam],
        "control: a finished stage shows the higher-ranked seam in the one slot"
    );
    assert_eq!(run(true)?, vec![AgentBriefWhyNowReason::SameFileSeam]);
    Ok(())
}

/// #20321: the functions listed as fully judged are the changed ones no
/// unjudged seam sits in, and nothing whose span was not resolved.
#[test]
fn only_changed_functions_without_an_unjudged_seam_are_listed_as_judged() -> Result<(), String> {
    let config = RiprConfig::default();
    let file = "src/changed.rs";
    let owner = |line, name: &str| AgentBriefChangedOwner::new(file, line, name);
    let judged_with = |unjudged: &[usize]| -> Result<(usize, Vec<String>), String> {
        let working_set =
            AgentBriefResolvedWorkingSet::base("main", vec![AgentBriefLine::new(file, 10)])
                .with_enclosing_owners(vec![
                    owner(10, "changed::fixed").with_owner_lines((8, 14)),
                    // A second changed line of the same function adds no row.
                    owner(12, "changed::fixed").with_owner_lines((8, 14)),
                    owner(32, "changed::outer").with_owner_lines((30, 40)),
                    owner(32, "changed::inner").with_owner_lines((31, 33)),
                    owner(50, "changed::no_span"),
                ]);
        let mut brief =
            BoundedAgentBrief::new(&working_set, 10, AgentBriefPolicy::from_config(&config))?;
        for (ordinal, line) in unjudged.iter().enumerate() {
            brief.observe(
                ordinal,
                classified(
                    file,
                    *line,
                    "changed::seam",
                    "n > 0",
                    SeamGripClass::ActivationUnknown,
                ),
            )?;
        }
        let selection = brief.selection()?;
        Ok((
            selection.omitted_static_limited,
            selection
                .fully_judged_changed_functions
                .iter()
                .map(|function| function.owner.clone())
                .collect(),
        ))
    };
    // Line 100 is in no changed function: every resolved one is judged.
    assert_eq!(
        judged_with(&[100])?,
        (
            1,
            vec![
                "changed::fixed".to_string(),
                "changed::outer".to_string(),
                "changed::inner".to_string()
            ]
        )
    );
    // Both ends of a span count as inside it, the lines beside it do not.
    for line in [8, 14] {
        let (_, judged) = judged_with(&[line])?;
        assert_eq!(judged, ["changed::outer", "changed::inner"], "{line}");
    }
    for line in [7, 15] {
        let (_, judged) = judged_with(&[line])?;
        assert_eq!(judged.len(), 3, "{line}");
    }
    // A nested function and its outer one never vouch for each other.
    for line in [32, 38] {
        let (_, judged) = judged_with(&[100, line])?;
        assert_eq!(judged, ["changed::fixed"], "{line}");
    }
    Ok(())
}

/// #20502: a changed function whose seam `#[mutants::skip]` leaves out was
/// never judged, so the brief does not list it as fully judged.
#[test]
fn a_function_with_an_opted_out_seam_is_not_listed_as_judged() -> Result<(), String> {
    use crate::analysis::owner_opt_out::OwnerOptOutReason;
    let config = RiprConfig::default();
    let file = "src/changed.rs";
    let judged_with = |opt_out: Option<OwnerOptOutReason>| -> Result<Vec<String>, String> {
        let working_set =
            AgentBriefResolvedWorkingSet::base("main", vec![AgentBriefLine::new(file, 10)])
                .with_enclosing_owners(vec![
                    AgentBriefChangedOwner::new(file, 10, "changed::skipped")
                        .with_owner_lines((8, 14)),
                    AgentBriefChangedOwner::new(file, 32, "changed::other")
                        .with_owner_lines((30, 40)),
                ]);
        let mut brief =
            BoundedAgentBrief::new(&working_set, 10, AgentBriefPolicy::from_config(&config))?;
        // Strongly gripped, so without the opt-out nothing is unjudged.
        let mut entry = classified(
            file,
            10,
            "changed::skipped",
            "n > 0",
            SeamGripClass::StronglyGripped,
        );
        entry.seam = entry.seam.with_owner_opt_out(opt_out);
        brief.observe(0, entry)?;
        Ok(brief
            .selection()?
            .fully_judged_changed_functions
            .iter()
            .map(|function| function.owner.clone())
            .collect())
    };
    assert_eq!(
        judged_with(None)?,
        ["changed::skipped", "changed::other"],
        "control: the same seam without the attribute is judged"
    );
    assert_eq!(
        judged_with(Some(OwnerOptOutReason::MutantsSkip))?,
        ["changed::other"]
    );
    Ok(())
}

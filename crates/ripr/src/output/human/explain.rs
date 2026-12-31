//! The section `ripr explain` adds after the finding block (#5356).
//!
//! `check --format human-full` shows a window of the evidence. `explain` is
//! the drill-in, so it lists every retained test ripr examined with what it
//! concluded about each one, says what a test would need to change the
//! verdict, and spells out each stop reason.
//!
//! Each fact renders exactly once (the agent-efficiency study, Nov 2-4, measured
//! the explain context triple-rendering each related test's assertion and
//! repeating the observation hedge once per mention): rows inside the Evidence
//! window keep their assertion and miss sentence in the Evidence row, and the
//! verdict block below references that row instead of re-listing either, and
//! counts those tests by verdict when several share one (#20589). Rows
//! beyond the window have no Evidence row, so their full verdict and checked
//! assertion stay here — they are the only copy.

use crate::domain::{
    ASSERTION_SHAPED_NO_STATIC_PATH_NEXT_STEP, ASSERTION_SHAPED_REACHABLE_UNREVEALED_NEXT_STEP,
    ASSERTION_SHAPED_WEAKLY_EXPOSED_NEXT_STEP, BUILD_SCRIPT_NO_STATIC_PATH_NEXT_STEP,
    ExposureClass, Finding, OracleStrength, PROGRAM_ENTRY_NEXT_STEP, ProbeFamily, RelatedTest,
    RelatedTestMiss, StaticLimitKind, StopReason, exact_assertion_fact, input_boundary_fact,
};
use crate::output::path::display_path;
use crate::output::related_test_miss::{checked_assertion_text, related_test_miss_reason};

/// How many leading assertion rows the Evidence window renders
/// (`evidence_lines::MAX_RELATED_TESTS_SHOWN`): those rows carry the
/// assertion and miss sentence the verdict block would otherwise repeat.
const EVIDENCE_WINDOW_ROWS: usize = super::evidence_lines::MAX_RELATED_TESTS_SHOWN;

/// Pointer appended to a verdict whose facts the Evidence rows above already
/// state, so the drill-in keeps the verdict label without re-listing the
/// reason or assertion.
const EVIDENCE_REFERENCE: &str = " (see Evidence above)";

pub(crate) fn render_verdict_explanation(
    finding: &Finding,
    owner_signature: Option<&str>,
) -> String {
    let mut out = String::from("\nWhy this verdict\n");
    let total = finding.related_tests_total();
    if finding.related_tests.is_empty() {
        // #17157/#17084: a test may reach the owner through a path ripr
        // does not trace; the verdict must not say no related test exists.
        if super::sections::untraced_reach_no_path_finding(finding) {
            out.push_str(
                "  ripr linked no test to this change; a test may reach it through a call path ripr does not trace.\n",
            );
        } else {
            out.push_str("  ripr found no test related to this change.\n");
        }
    } else {
        // `related_tests` holds one row per matched assertion, so a test can
        // appear more than once; print each test once with every assertion
        // it was judged by.
        let groups = group_rows_by_test(&finding.related_tests);
        out.push_str(&tests_examined_line(
            groups.len(),
            finding
                .related_tests
                .iter()
                .filter(|row| row.oracle.is_some())
                .count(),
            finding.related_tests.len(),
            total,
        ));
        // #20589: tests the Evidence rows already cover in full are counted by
        // verdict instead of being named a second time.
        let mut covered: Vec<(String, usize)> = Vec::new();
        for rows in &groups {
            if let Some(label) = fully_covered_label(rows, finding) {
                match covered.iter_mut().find(|(known, _)| *known == label) {
                    Some((_, count)) => *count += 1,
                    None => covered.push((label, 1)),
                }
            }
        }
        covered.retain(|(_, count)| *count > 1);
        for (label, count) in &covered {
            out.push_str(&format!(
                "  - {count} tests listed under Evidence above: {label}\n"
            ));
        }
        for rows in groups {
            if fully_covered_label(&rows, finding)
                .is_some_and(|label| covered.iter().any(|(known, _)| *known == label))
            {
                continue;
            }
            // The test is judged by its strongest assertion; a weaker row's
            // reason must not speak for a test that also asserts exactly.
            let (lead_index, lead) = lead_row(&rows);
            let lead_verdict = row_verdict(lead, finding);
            // #8746: when the lead row's assertion text was not recorded but
            // another row of the same test printed one below, the bare
            // "assertion not recorded" fallback is suppressed — it would
            // contradict the `checked:` lines the reader is about to see.
            let group_printed_an_assertion = rows.iter().any(|(_, row)| row.oracle.is_some());
            // Rows inside the Evidence window already state their assertion
            // and miss sentence in the Evidence rows above; the verdict block
            // keeps the verdict label and points there instead of re-listing
            // the reason or the assertion. The reference is honest only when
            // an Evidence row actually carries the facts, so a row with a
            // recorded miss (or a recorded assertion) but no Evidence slot
            // keeps its full form below.
            let lead_covered = evidence_window_covers(lead_index, lead, finding);
            if lead_verdict == ASSERTION_NOT_RECORDED && group_printed_an_assertion {
                out.push_str(&format!(
                    "  - {}:{} {}\n",
                    crate::output::path::prose_path_text(&display_path(&lead.file)),
                    lead.line,
                    crate::output::path::prose_path_text(&lead.name)
                ));
            } else if lead_covered {
                out.push_str(&format!(
                    "  - {}:{} {}: {}{EVIDENCE_REFERENCE}\n",
                    crate::output::path::prose_path_text(&display_path(&lead.file)),
                    lead.line,
                    crate::output::path::prose_path_text(&lead.name),
                    lead_verdict_label(lead, finding)
                ));
            } else {
                out.push_str(&format!(
                    "  - {}:{} {}: {lead_verdict}\n",
                    crate::output::path::prose_path_text(&display_path(&lead.file)),
                    lead.line,
                    crate::output::path::prose_path_text(&lead.name)
                ));
            }
            for (index, row) in &rows {
                if let Some(oracle) = &row.oracle {
                    if evidence_window_covers(*index, row, finding) {
                        // The assertion and this row's verdict are in the
                        // Evidence row above; re-listing them here would
                        // duplicate facts the reader just read.
                        continue;
                    }
                    let verdict = row_verdict(row, finding);
                    let note = if verdict == lead_verdict {
                        String::new()
                    } else {
                        format!(" ({verdict})")
                    };
                    out.push_str(&format!(
                        "      checked: {}{note}\n",
                        checked_assertion_text(oracle)
                    ));
                }
            }
        }
    }
    let needs = verdict_changers(finding, owner_signature);
    if !needs.is_empty() {
        out.push_str("  To change the verdict, a test needs to:\n");
        for need in needs {
            out.push_str(&format!("  - {need}\n"));
        }
    }
    if matches!(
        finding.class,
        ExposureClass::InfectionUnknown
            | ExposureClass::PropagationUnknown
            | ExposureClass::StaticUnknown
    ) || crate::output::next_step::unresolved_edge_guidance(finding).is_some()
    {
        let step = crate::output::next_step::reconcile_next_step(finding);
        if finding.recommended_next_step.is_some() {
            // The `Next step` section above prints this same step
            // (`reconcile_next_step`); repeating a paragraph-long step here
            // doubled the longest text in the drill-in. Say what kind of
            // result this is and point at the step instead.
            out.push_str(
                "  ripr could not settle this statically; Next step above says what to do about it.\n",
            );
        } else if !step.is_empty() {
            out.push_str("  To investigate this uncertainty:\n");
            out.push_str(&format!("  - {step}\n"));
        }
    }
    // Stop reasons are not repeated here: the `Stop reasons:` section above
    // renders `effective_stop_reasons()`, which equals `finding.stop_reasons`
    // whenever that list is non-empty, each with its sentence and Next line.
    out
}

/// `Tests examined: N (M assertions)`. `M` counts only rows whose assertion
/// ripr recorded: a related-test row is an evidence record, and an
/// assertion-free test keeps one row with no assertion (`oracle: None`), so
/// counting rows would report assertions a test does not have. When ripr
/// kept fewer rows than it examined, the dropped rows' assertions are
/// unknown, so the window is disclosed in rows.
fn tests_examined_line(
    tests: usize,
    recorded_assertions: usize,
    kept_rows: usize,
    total_rows: usize,
) -> String {
    let assertions = match recorded_assertions {
        0 => "no assertion recorded".to_string(),
        1 => "1 assertion".to_string(),
        n => format!("{n} assertions"),
    };
    if total_rows > kept_rows {
        format!(
            "  Tests examined: {tests} listed ({assertions}; showing {kept_rows} of \
             {total_rows} matched rows, ripr keeps the most closely related)\n"
        )
    } else {
        format!("  Tests examined: {tests} ({assertions})\n")
    }
}

/// What ripr concluded about one assertion row.
fn row_verdict(row: &RelatedTest, finding: &Finding) -> String {
    match related_test_miss_reason(row, &finding.probe.family) {
        Some(why) => format!(
            "{}: {why}",
            crate::output::related_test_miss::related_test_miss_label(row)
        ),
        None => match &row.oracle {
            Some(_) => crate::output::related_test_miss::oracle_projection(
                &row.oracle_strength,
                &row.oracle_kind,
                true,
            ),
            // #8746: the row is a retention fact, not evidence the test
            // lacks an oracle — the test may well assert something ripr
            // simply did not keep. Name the limit in user vocabulary
            // instead of the producer's "no oracle row" record shape.
            None => ASSERTION_NOT_RECORDED.to_string(),
        },
    }
}

/// #8746: user-facing label for a row whose assertion text ripr did not
/// retain. Shared so the render loop can recognize and suppress the bare
/// fallback when the same test's other rows already printed an assertion.
const ASSERTION_NOT_RECORDED: &str = "assertion not recorded";

/// Strongest first, so the minimum is the assertion a test is judged by.
fn strength_order(strength: &OracleStrength) -> u8 {
    match strength {
        OracleStrength::Strong => 0,
        OracleStrength::Medium => 1,
        OracleStrength::Weak => 2,
        OracleStrength::Smoke => 3,
        OracleStrength::Unknown => 4,
        OracleStrength::None => 5,
    }
}

/// Rows of the same test (name, file, line), in first-seen order, with each
/// row's index into `finding.related_tests` so the loop can tell which rows
/// the Evidence window above already rendered.
fn group_rows_by_test(rows: &[RelatedTest]) -> Vec<Vec<(usize, &RelatedTest)>> {
    let mut groups: Vec<Vec<(usize, &RelatedTest)>> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        match groups.iter_mut().find(|group| {
            group[0].1.name == row.name
                && group[0].1.file == row.file
                && group[0].1.line == row.line
        }) {
            Some(group) => group.push((index, row)),
            None => groups.push(vec![(index, row)]),
        }
    }
    groups
}

/// The row a test is judged by: its strongest assertion, first seen on a tie.
fn lead_row<'a>(rows: &[(usize, &'a RelatedTest)]) -> (usize, &'a RelatedTest) {
    rows.iter()
        .copied()
        .min_by_key(|(index, row)| (strength_order(&row.oracle_strength), *index))
        .unwrap_or(rows[0])
}

/// The verdict label of a test whose every row the Evidence window shows, so
/// naming the test again adds no fact.
fn fully_covered_label(rows: &[(usize, &RelatedTest)], finding: &Finding) -> Option<String> {
    let (_, lead) = lead_row(rows);
    rows.iter()
        .all(|(index, row)| evidence_window_covers(*index, row, finding))
        .then(|| lead_verdict_label(lead, finding))
}

/// Whether the Evidence window renders this row: the window shows the leading
/// [`EVIDENCE_WINDOW_ROWS`] assertion rows, and a row's facts (assertion and
/// miss sentence) appear there whenever the row kept its assertion or carries
/// a miss reason. A row with neither — the retention fact #8746 glosses — has
/// no Evidence row carrying its verdict, so the verdict block stays the only
/// copy and renders the full form.
fn evidence_window_covers(index: usize, row: &RelatedTest, finding: &Finding) -> bool {
    index < EVIDENCE_WINDOW_ROWS
        && (row.oracle.is_some() || related_test_miss_reason(row, &finding.probe.family).is_some())
}

/// The short verdict label for a covered lead row: the miss/unconfirmed word
/// when the row carries a reason (the sentence itself is in the Evidence row),
/// otherwise the oracle projection or retention verdict as usual.
fn lead_verdict_label(row: &RelatedTest, finding: &Finding) -> String {
    if related_test_miss_reason(row, &finding.probe.family).is_some() {
        crate::output::related_test_miss::related_test_miss_label(row).to_string()
    } else {
        row_verdict(row, finding)
    }
}

/// Whether the finding stopped at a reach edge ripr could not resolve, which
/// no test shape is promised to close.
fn reach_edge_unresolved(finding: &Finding) -> bool {
    finding.effective_stop_reasons().iter().any(|reason| {
        matches!(
            reason,
            StopReason::MaxDepthReached
                | StopReason::TransitiveReachUnresolved
                | StopReason::MacroReachUnresolved
        )
    }) || matches!(
        finding.static_limit_kind,
        Some(
            StaticLimitKind::RustTransitiveReachUnresolved
                | StaticLimitKind::RustIntegrationPublicApiPathUnresolved
                | StaticLimitKind::RustMacroReachUnresolved
        )
    )
}

/// What a test would have to do for ripr to see a discriminator, one line per
/// distinct miss. Only gap classes with a repair step get this list: for
/// `exposed` there is nothing to change, for the unknown classes ripr has not
/// established what is missing, and a gap whose next step was withheld (an
/// exact oracle already covers the direct sink) indicates no assertion repair.
/// Build-script and assertion-helper guidance already describes the appropriate
/// action, so the generic test recipe would be misleading.
fn verdict_changers(finding: &Finding, owner_signature: Option<&str>) -> Vec<String> {
    // Base-side evidence (`base_deleted`, `moved_or_renamed`) is not a
    // candidate edit target: its Next step recommends no test change, so a
    // test recipe here would contradict it (#15271).
    if finding.source_currentness.is_base_side()
        || crate::output::next_step::unresolved_edge_guidance(finding).is_some()
    {
        return Vec::new();
    }
    if !matches!(
        finding.class,
        ExposureClass::NoStaticPath
            | ExposureClass::ReachableUnrevealed
            | ExposureClass::WeaklyExposed
    ) || matches!(
        finding.recommended_next_step.as_deref(),
        None | Some(
            BUILD_SCRIPT_NO_STATIC_PATH_NEXT_STEP
                | PROGRAM_ENTRY_NEXT_STEP
                | ASSERTION_SHAPED_NO_STATIC_PATH_NEXT_STEP
                | ASSERTION_SHAPED_REACHABLE_UNREVEALED_NEXT_STEP
                | ASSERTION_SHAPED_WEAKLY_EXPOSED_NEXT_STEP
        )
    ) {
        return Vec::new();
    }
    // #7796: the recipe names the owner; when the observed call shape is
    // available (the same producer `ripr agent stub` reads), the name carries
    // its signature so the user is not sent to the source to learn how to
    // call it. This is observed source data, not a synthesized assertion.
    let owner = owner_signature
        .map(|signature| format!("`{signature}`"))
        .or_else(|| {
            finding
                .probe
                .owner
                .as_ref()
                .and_then(|owner| owner.0.rsplit("::").next().map(str::to_string))
                .filter(|name| !name.is_empty())
                .map(|name| format!("`{name}`"))
        })
        .unwrap_or_else(|| "the changed code".to_string());
    // An unresolved reach edge may end at a private helper no test can name,
    // so a recipe that tells the reader to call the owner would promise a fix
    // an exact public-API assertion cannot deliver (#10220).
    let unresolved_edge = reach_edge_unresolved(finding);
    let conditional_call = format!(
        "call {owner} directly if tests can name it; if it is a private helper behind a \
         public API, this edge can stay unresolved even with an exact assertion"
    );
    let mut needs: Vec<String> = Vec::new();
    let mut push = |need: String| {
        if !needs.contains(&need) {
            needs.push(need);
        }
    };
    if finding.related_tests.is_empty() {
        push(if unresolved_edge {
            format!("{conditional_call}; assert on its result")
        } else {
            format!("call {owner} and assert on its result")
        });
    }
    for test in &finding.related_tests {
        let Some(miss) = test.miss else { continue };
        push(match miss {
            RelatedTestMiss::NoCallPath if unresolved_edge => conditional_call.clone(),
            RelatedTestMiss::NoCallPath => format!("call {owner}, directly or through a helper"),
            RelatedTestMiss::NoAssertion | RelatedTestMiss::AssertionNotObserving => {
                format!("assert on what {owner} returns or changes")
            }
            // An admission limit alone cannot tell the reader to replace a check.
            RelatedTestMiss::AssertionNotCredited | RelatedTestMiss::AssertionAdmissionUnproven => {
                continue;
            }
            RelatedTestMiss::AssertionInert => {
                "use a plain, always-run `assert_eq!`/`assert!` ripr can resolve".to_string()
            }
            // An assertion shown ungraded checks another behavior; the exact
            // discriminator named below is the assertion to add (#20254).
            RelatedTestMiss::ObservationUnconfirmed
                if test.oracle_strength == OracleStrength::Unknown
                    && exact_assertion_fact(
                        &finding.activation.missing_discriminators,
                        &finding.probe.family,
                    )
                    .is_some() =>
            {
                continue;
            }
            RelatedTestMiss::ObservationUnconfirmed => {
                "assert on the changed value itself, by name".to_string()
            }
            // #13037 review: the assertion is already exact-shaped; what it
            // lacks is an expected value independent of the asserted one.
            RelatedTestMiss::WeakAssertion
                if test
                    .oracle
                    .as_deref()
                    .is_some_and(crate::analysis::compares_value_with_its_own_copy) =>
            {
                "compare against an independent expected value, not a copy of the asserted value"
                    .to_string()
            }
            RelatedTestMiss::WeakAssertion => {
                "assert the exact value, not only success or presence".to_string()
            }
            // These needs are added once below, from the finding itself.
            RelatedTestMiss::MissingInput | RelatedTestMiss::MissingExactAssertion => continue,
        });
    }
    // A missing discriminator is a need whether or not any listed test got
    // far enough to be judged on it. A predicate boundary is an input a test
    // must use, as is an unselected match arm (RIPR-SPEC-0229) or an
    // unentered guard (RIPR-SPEC-0263); an error
    // variant or field value is an assertion it must make.
    let facts = &finding.activation.missing_discriminators;
    if let Some(fact) = input_boundary_fact(facts, &finding.probe.family) {
        push(match finding.probe.family {
            ProbeFamily::MatchArm => format!("use an input that selects arm `{} =>`", fact.value),
            // RIPR-SPEC-0263: the value is the guard, `if x > 10`.
            ProbeFamily::SideEffect | ProbeFamily::CallDeletion => {
                format!("use an input that enters `{}`", fact.value)
            }
            // #11147: a returned error variant under an unentered guard.
            _ if fact
                .reason
                .starts_with(crate::domain::GUARD_UNENTERED_REASON_PREFIX) =>
            {
                format!("use an input that enters `{}`", fact.value)
            }
            _ => format!("use an input that reaches `{}`", fact.value),
        });
    }
    if let Some(fact) = exact_assertion_fact(facts, &finding.probe.family) {
        push(format!("assert the exact `{}`", fact.value));
    }
    // #8744: when the only flow-sink evidence says ripr could not classify
    // where the changed value ends up, a recipe that names what the owner
    // "returns or changes" asserts a target shape the evidence says is
    // unclassified. Keep the recipes — they remain the best static guess —
    // but qualify them so they do not read as settled targets.
    if !finding.flow_sinks.is_empty()
        && finding
            .flow_sinks
            .iter()
            .all(|sink| sink.kind == crate::domain::FlowSinkKind::Unknown)
    {
        push(
            "treat the assertion target as provisional: ripr could not classify \
             where the changed value ends up"
                .to_string(),
        );
    }
    needs
}

#[cfg(test)]
mod tests;

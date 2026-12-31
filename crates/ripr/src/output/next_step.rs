/// Shared reconciliation logic for the `recommended_next_step` /
/// `suggested_next_action` field across all output surfaces.
///
/// The `recommended_next_step` string is produced in the analysis layer, which
/// cannot see the output-layer validator flip (`repair_packet_ready`). When the
/// validator determines the packet IS complete, the raw string still contains
/// the blocked-case tail "no actionable repair packet is emitted until …".
/// Every renderer (human, JSON, SARIF) MUST call `reconcile_next_step` so that
/// all machine surfaces agree — none can serialize the raw field directly.
///
/// RIPR-SPEC-0088 §PR8: the correction happens at render time in the output
/// layer. The analysis layer stays clean.
use crate::domain::{ASSERTION_NOT_CREDITED_PREFIX, ExposureClass, Finding, LanguageId};
use crate::output::gap_vocabulary::unresolved_expected_value_site;
use crate::output::human::plain_static_limit;
use crate::output::preview_actionability::preview_actionability_for;
use crate::output::python_repair_card::python_repair_card;

/// Opening of the TypeScript producer's generic "add an assertion" step.
const ADD_ASSERTION_STEP: &str =
    "TypeScript preview advisory: add or strengthen a focused assertion for the missing check";

/// Sentence embedded in producer next steps when the human report carries the
/// typed `Not credited:` line separately (#21856).
const NOT_CREDITED_NOTE_REFERRER: &str = r#"the "not credited" note says why"#;

/// Reconciled next step for machine-only surfaces (GitHub annotations, SARIF)
/// that do not print the human `Not credited:` field.
///
/// Inlines the typed refusal reason from evidence instead of pointing at the
/// human-only note.
pub(crate) fn self_contained_next_step(finding: &Finding) -> String {
    inline_not_credited_note_reference(reconcile_next_step(finding), finding)
}

/// [`structured_next_step`] for the same machine-only surfaces: the by-hand step
/// of a Python limit, and the refusal reason in full.
pub(crate) fn self_contained_structured_step(finding: &Finding) -> String {
    inline_not_credited_note_reference(structured_next_step(finding), finding)
}

fn inline_not_credited_note_reference(step: String, finding: &Finding) -> String {
    if !step.contains(NOT_CREDITED_NOTE_REFERRER) {
        return step;
    }
    let referrer_with_period = format!("; {NOT_CREDITED_NOTE_REFERRER}.");
    let referrer_without_period = format!("; {NOT_CREDITED_NOTE_REFERRER}");
    let Some(collapsed) = not_credited_reason_for_machine_surfaces(&finding.evidence) else {
        return step
            .replace(&referrer_with_period, ".")
            .replace(&referrer_without_period, "");
    };
    if collapsed.is_empty() {
        return step
            .replace(&referrer_with_period, ".")
            .replace(&referrer_without_period, "");
    }
    let replacement = format!("; {collapsed}.");
    step.replace(&referrer_with_period, &replacement)
        .replace(&referrer_without_period, &format!("; {collapsed}"))
}

/// Full refusal reason for machine surfaces (#21856).
///
/// Classifier evidence is `{PREFIX}{location}: {reason}` where `location`
/// ends with `path:line` (no space after `:`). Split on the first `": "`
/// so a reason that contains `": "` (for example inside `panic!("a: b")`) is
/// not truncated the way [`crate::domain::assertion_not_credited_reason`]'s
/// last-split read-back is.
fn not_credited_reason_for_machine_surfaces(evidence: &[String]) -> Option<String> {
    let entry = evidence
        .iter()
        .find_map(|line| line.strip_prefix(ASSERTION_NOT_CREDITED_PREFIX))?;
    let entry = entry.trim();
    let (_, reason) = entry.split_once(": ")?;
    let collapsed = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    let collapsed = collapsed.trim_end_matches('.').trim();
    if collapsed.is_empty() {
        return None;
    }
    Some(collapsed.to_string())
}

/// Return the reconciled next-step string for `finding`.
///
/// For a finding with `repair_packet_ready: true` the blocked-case tail
/// "; no actionable repair packet is emitted until …" is stripped and replaced
/// with "; the repair packet is complete (advisory: `ripr context --at <finding-id>` prints it; `ripr repair` covers Rust files only)."
///
/// Named Rust public-API/helper path limits with retained edge evidence get
/// evidence-specific guidance explaining why tests cannot close that edge,
/// or, when the producer recorded a test in the owner's own file, that a
/// direct test there is one ripr can read (#18998).
/// For all other findings (incomplete packets or non-TypeScript/JS) the raw
/// `recommended_next_step` value is returned unchanged, preserving the
/// blocked-state disclosure on the output surfaces.
///
/// Returns an empty string when `finding.recommended_next_step` is `None`.
pub(crate) fn reconcile_next_step(finding: &Finding) -> String {
    // #11905: base-side evidence is not a candidate edit target and MCP refuses
    // it as `not_candidate_actionable`. Every surface that reads the next step
    // takes this refusal here instead of a "add an assertion" instruction.
    if finding.recommended_next_step.is_some() && finding.source_currentness.is_base_side() {
        return format!(
            "Not a candidate edit target ({}): the changed source is not current on the candidate side, so this finding recommends no test change.",
            finding.source_currentness.as_str()
        );
    }
    if let Some(guidance) = unresolved_edge_guidance(finding) {
        return guidance;
    }
    let step = match finding.recommended_next_step.as_deref() {
        Some(s) => s,
        None => return String::new(),
    };

    let actionable = preview_actionability_for(finding)
        .map(|a| a.repair_packet_ready)
        .unwrap_or(false);

    if !actionable {
        // Blocked or non-preview: surface the raw string unmodified so the
        // real blocked-state disclosure is preserved on all three surfaces.
        // The one addition: when an existing assertion's expected value could
        // not be read, that test may already cover the change, so look there
        // before adding an assertion (#20570).
        if finding.class == ExposureClass::WeaklyExposed
            && let Some(site) = unresolved_expected_value_site(finding)
            && let Some(ask) = step.strip_prefix(ADD_ASSERTION_STEP)
        {
            return format!(
                "TypeScript preview advisory: check by hand whether the test at `{site}` already covers this change; only if it does not, add or strengthen a focused assertion for the missing check{ask}"
            );
        }
        return step.to_string();
    }

    // Strip the contradictory "; no actionable repair packet is emitted until
    // …" tail and replace it with an actionable confirmation.
    let head = step
        .split("; no actionable repair packet is emitted until")
        .next()
        .unwrap_or(step)
        .trim_end_matches(['.', ' '])
        .to_string();
    format!(
        "{head}; the repair packet is complete (advisory: `ripr context --at <finding-id>` prints it; `ripr repair` covers Rust files only)."
    )
}

/// What JSON, SARIF, GitHub annotations and MCP name as the next step:
/// [`reconcile_next_step`], or, where the producer gave none, the by-hand step
/// of a Python finding that an analysis limit stops ([`python_limit_step`]).
/// The human view words that step in its `Safe next action` line and asks
/// [`reconcile_next_step`], so it never prints the step twice.
pub(crate) fn structured_next_step(finding: &Finding) -> String {
    let step = reconcile_next_step(finding);
    if !step.is_empty() || finding.source_currentness.is_base_side() {
        return step;
    }
    python_limit_step(finding)
        .map(|step| format!("Python preview: {step}."))
        .unwrap_or_default()
}

/// #18721, #22810: why ripr cannot judge a Python finding that a named analysis
/// limit stops, and the one step left, a check by hand. `None` for an `exposed`
/// finding, one with a repair card, and every other language. The agent `stop=`
/// line carries the same words.
pub(crate) fn python_limit_step(finding: &Finding) -> Option<String> {
    if finding.language != Some(LanguageId::Python)
        || finding.class == ExposureClass::Exposed
        || python_repair_card(finding).is_some()
    {
        return None;
    }
    let limit = plain_static_limit(finding.static_limit_kind.as_ref()?.as_str());
    Some(format!(
        "an analysis limit ({limit}) keeps ripr from judging whether a test notices this preview-language change, so no guided repair is offered; check by hand whether a test observes it"
    ))
}

/// The caller search stopped before it covered every candidate file.
/// A wider run can resolve this limit without editing any tests.
pub(crate) fn partial_reach_search(finding: &Finding) -> bool {
    finding.static_limit_kind == Some(crate::domain::StaticLimitKind::RustTransitiveReachUnresolved)
        && limitation_detail(finding, crate::domain::LIMITATION_ANALYZER_ROUTE_PREFIX)
            == Some("analysis/workspace/select")
}

/// Evidence-specific guidance for a named unresolved edge. This changes only
/// the explanation; it neither clears the limitation nor admits a repair.
pub(crate) fn unresolved_edge_guidance(finding: &Finding) -> Option<String> {
    // Preserve the public optional-field contract uniformly across renderers.
    let step = finding.recommended_next_step.as_ref()?;
    // #15320: the producer's own text names the owner and the computed input;
    // tests cannot change this static result, so it never reads as a gap.
    if finding.static_limit_kind == Some(crate::domain::StaticLimitKind::RustComputedArmInput) {
        return Some(step.clone());
    }
    if !matches!(
        finding.static_limit_kind,
        Some(
            crate::domain::StaticLimitKind::RustTransitiveReachUnresolved
                | crate::domain::StaticLimitKind::RustIntegrationPublicApiPathUnresolved
        )
    ) {
        return None;
    }
    let detail = |prefix: &str| limitation_detail(finding, prefix);
    // A partial search can be retried with a wider index. Keep its scope
    // and rerun instructions instead of describing a known helper path.
    if partial_reach_search(finding) {
        return Some(step.clone());
    }
    // The proc-macro abstention names its own cause and next step; the helper
    // path retained beside it must not offer a second explanation (#15309).
    if finding
        .evidence
        .iter()
        .any(|line| line.trim().starts_with("proc_macro_expansion:"))
    {
        return None;
    }
    // #21363: the producer already names the test file and what it uses there.
    if step.starts_with("No test is seen calling `") {
        return Some(match direct_test_route(finding) {
            // #18998: a test beside that one can call the owner itself.
            Some(route) => format!(
                "{step} {route}: a test there that calls it directly and asserts its result is one ripr can read. This limitation does not establish a missing test."
            ),
            None => format!("{step} This limitation does not establish a missing test."),
        });
    }
    let edge = detail(crate::domain::LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX)?;
    let boundary = detail(crate::domain::LIMITATION_HELPER_BOUNDARY_PREFIX)
        .map(|boundary| format!(" ({boundary})"))
        .unwrap_or_default();
    // #18998: when the test that reaches the entry lives in the owner's own
    // file, a test beside it can call the owner directly, and ripr reads a
    // direct call. Saying tests cannot close the limit would be false there.
    if let Some(route) = direct_test_route(finding) {
        return Some(format!(
            "ripr cannot trace {edge}{boundary}, so it cannot tell whether the existing tests notice this change. {route}: a test there that calls it directly and asserts its result is one ripr can read. Inspect the existing assertions first; this limitation does not establish a missing test."
        ));
    }
    Some(format!(
        "Tests through the public API cannot close this static-analysis limitation: ripr cannot trace {edge}{boundary}. Inspect the named path and existing assertions through the public API; add a test only for an independently confirmed gap. This limitation does not establish a missing test."
    ))
}

/// The trimmed, non-empty text after `prefix` in the finding's evidence.
fn limitation_detail<'a>(finding: &'a Finding, prefix: &str) -> Option<&'a str> {
    finding
        .evidence
        .iter()
        .find_map(|line| line.trim().strip_prefix(prefix).map(str::trim))
        .filter(|value| !value.is_empty())
}

/// The direct test the producer says can close a helper-path limit, when the
/// test that reaches the entry lives in the owner's own file (#18998).
fn direct_test_route(finding: &Finding) -> Option<&str> {
    if finding.static_limit_kind
        != Some(crate::domain::StaticLimitKind::RustTransitiveReachUnresolved)
    {
        return None;
    }
    limitation_detail(finding, crate::domain::LIMITATION_DIRECT_TEST_ROUTE_PREFIX)
}

/// The guidance a finding's own next step leads with when ripr cannot trace a
/// named edge on a candidate-side finding ([`reconcile_next_step`]). The agent
/// `stop=` lines carry it (#17221). A base-side finding never takes it; it is
/// not a current edit target.
pub(crate) fn analyzer_limitation_guidance(finding: &Finding) -> Option<String> {
    if finding.source_currentness.is_base_side() {
        return None;
    }
    unresolved_edge_guidance(finding)
}

/// Whether that guidance says a test cannot close the limitation, so a surface
/// that would otherwise prescribe one (the human closing `Note:`, #17336) must
/// not. False when the guidance names a direct test that ripr can read
/// (#18998): there a co-located test is the right advice.
pub(crate) fn tests_cannot_close_limitation(finding: &Finding) -> bool {
    !partial_reach_search(finding)
        && analyzer_limitation_guidance(finding).is_some()
        && direct_test_route(finding).is_none()
}

#[cfg(test)]
mod tests;

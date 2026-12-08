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
use crate::domain::Finding;
use crate::output::preview_actionability::preview_actionability_for;

/// Return the reconciled next-step string for `finding`.
///
/// For a finding with `repair_packet_ready: true` the blocked-case tail
/// "; no actionable repair packet is emitted until …" is stripped and replaced
/// with "; the repair packet is complete (advisory: `ripr context --at <finding-id>` prints it; `ripr repair` covers Rust files only)."
///
/// Named Rust public-API/helper path limits with retained edge evidence get
/// evidence-specific guidance explaining why tests cannot close that edge.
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

/// Evidence-specific guidance for a named unresolved edge. This changes only
/// the explanation; it neither clears the limitation nor admits a repair.
pub(crate) fn unresolved_edge_guidance(finding: &Finding) -> Option<String> {
    // Preserve the public optional-field contract uniformly across renderers.
    finding.recommended_next_step.as_ref()?;
    if !matches!(
        finding.static_limit_kind,
        Some(
            crate::domain::StaticLimitKind::RustTransitiveReachUnresolved
                | crate::domain::StaticLimitKind::RustIntegrationPublicApiPathUnresolved
        )
    ) {
        return None;
    }
    let detail = |prefix: &str| {
        finding
            .evidence
            .iter()
            .find_map(|line| line.trim().strip_prefix(prefix).map(str::trim))
            .filter(|value| !value.is_empty())
    };
    // The proc-macro abstention names its own cause and next step; the helper
    // path retained beside it must not offer a second explanation (#15309).
    if finding
        .evidence
        .iter()
        .any(|line| line.trim().starts_with("proc_macro_expansion:"))
    {
        return None;
    }
    let edge = detail(crate::domain::LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX)?;
    let boundary = detail(crate::domain::LIMITATION_HELPER_BOUNDARY_PREFIX)
        .map(|boundary| format!(" ({boundary})"))
        .unwrap_or_default();
    Some(format!(
        "Tests cannot close this static-analysis limitation: ripr cannot trace {edge}{boundary}. Inspect the named path and existing assertions through the public API; add a test only for an independently confirmed gap. This limitation does not establish a missing test."
    ))
}

/// The route a static limitation leaves for its reader (#17336).
///
/// One owner decides whether a test can close the limitation on a finding, so
/// the agent `stop=` line and the human closing `Note:` say the same thing as
/// the finding's own next step ([`reconcile_next_step`]). A named unresolved
/// edge ([`unresolved_edge_guidance`]) is an analyzer limitation: its next step
/// says tests cannot close it, so no other surface may prescribe a test for it.
/// Every other static limit keeps the co-located-test route.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum StaticLimitRoute {
    /// ripr cannot trace a named edge; a test cannot close that limitation.
    AnalyzerLimitation,
    /// No test is shown to reach or observe the change; a test may close it.
    CoLocatedTest,
}

impl StaticLimitRoute {
    pub(crate) fn for_finding(finding: &Finding) -> Self {
        if !finding.source_currentness.is_base_side() && unresolved_edge_guidance(finding).is_some()
        {
            Self::AnalyzerLimitation
        } else {
            Self::CoLocatedTest
        }
    }

    /// The route clause the agent `stop=` lines print after their lead.
    pub(crate) fn agent_route(self) -> &'static str {
        match self {
            Self::AnalyzerLimitation => {
                "a test cannot close this analyzer limitation; confirm independently that an existing test observes the changed behavior (for example run the real tests) and add a test only for an independently confirmed gap"
            }
            Self::CoLocatedTest => {
                "the documented route is a co-located test that reaches and observes the changed behavior"
            }
        }
    }
}

/// The closing clause of the human no-path `Note:` when every finding is an
/// analyzer limitation a test cannot close (#17336): it agrees with each
/// finding's next step instead of telling the reader to add tests.
pub(crate) const ANALYZER_LIMITATION_NOTE_TAIL: &str = "tests cannot close ripr's tracing limitation, so add a test only if an independent check (for example running the real tests) confirms none does";

#[cfg(test)]
mod tests;

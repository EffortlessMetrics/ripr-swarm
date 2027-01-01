use super::{DiagnosticWitness, Finding, MissingDiscriminatorFact, RelatedTest, ValueFact};

#[derive(Clone, Debug, PartialEq)]
pub struct ContextPacket {
    pub version: &'static str,
    pub tool: &'static str,
    pub canonical_gap_id: Option<String>,
    pub probe: ContextPacketProbe,
    /// Which revision owns the packet finding's source (#3281): agent
    /// consumers must not treat `base_deleted` / `moved_or_renamed` /
    /// `unresolved_subject` packets as candidate edit targets.
    pub source_currentness: &'static str,
    /// The old-file line of a finding on removed code (#15335/#18014), the
    /// same value and semantics as the check finding's `base_line`;
    /// `probe.line` stays the current-file position. `None` when the
    /// producer did not name exactly one removed line.
    pub base_line: Option<usize>,
    /// The old path `base_line` counts in when the diff renamed the file
    /// (#18014), the same text as the check finding's `base_file`.
    pub base_file: Option<String>,
    /// The finding's exposure classification, the same `ExposureClass::as_str`
    /// value `ripr check --json` findings carry (#8743). The five `ripr`
    /// stage states below are documented as underdetermined — a `yes`
    /// discriminate grade does not mean a discriminator exists — so the
    /// packet states the verdict outright instead of making the consumer
    /// derive it.
    pub classification: &'static str,
    /// The finding's configured severity, the same `ConfigSeverity::as_str`
    /// value `ripr check --json` findings carry. `from_finding` seeds the
    /// class profile default; renderers holding a `RiprConfig` re-resolve it
    /// through `SeverityConfig::for_exposure` so a user override applies here
    /// exactly as it does on the check surface.
    pub severity: &'static str,
    /// The finding's confidence score (`0.0..=1.0`), wire-identical to the
    /// `confidence` float on the check finding (#8743).
    pub confidence: f32,
    /// Why `confidence` is capped for preview findings (#10700); empty for
    /// Rust. Wire-identical to the check finding's `confidence_basis`.
    pub confidence_basis: Vec<crate::domain::ConfidenceBasisEntry>,
    /// One plain-English "why capped" line; `None` when `confidence_basis`
    /// is empty.
    pub confidence_why_capped: Option<String>,
    pub ripr: ContextPacketRipr,
    /// Matched related-test rows before the packet's display window, using
    /// the finding's conservative retained-count fallback for legacy data.
    pub related_tests_total: usize,
    pub related_tests: Vec<RelatedTest>,
    pub observed_values: Vec<ValueFact>,
    pub missing_discriminators: Vec<MissingDiscriminatorFact>,
    pub witness: Option<DiagnosticWitness>,
    pub missing: Vec<String>,
    pub stop_reasons: Vec<String>,
    pub recommended_next_step: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextPacketProbe {
    pub id: String,
    pub family: String,
    pub delta: String,
    pub file: String,
    pub line: usize,
    /// Observed call shape of the function owning the changed line (the same
    /// producer `ripr agent stub` reads), e.g. `greet(name: &str) -> String`.
    /// `None` when the finding's recorded source does not own the analyzed
    /// root's checkout (non-`candidate_current`), when the source is missing
    /// or unparsed, when no function covers the changed line, or when the
    /// shape is not honestly nameable (#7796). Observed data only — no
    /// assertion value is synthesized.
    pub owner_signature: Option<String>,
    pub changed_expression: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextPacketRipr {
    pub reach: String,
    pub infect: String,
    pub propagate: String,
    pub observe: String,
    pub discriminate: String,
}

impl ContextPacket {
    /// `root` is the analyzed workspace root: the packet's location renders
    /// through the shared finding-location owner (#5996) so every surface
    /// names the finding's file with one string.
    pub fn from_finding(
        finding: &Finding,
        max_related_tests: usize,
        stop_reasons: Vec<String>,
        root: &std::path::Path,
    ) -> Self {
        Self::from_finding_with_missing(
            finding,
            max_related_tests,
            stop_reasons,
            root,
            finding.missing.clone(),
        )
    }

    pub(crate) fn from_finding_with_missing(
        finding: &Finding,
        max_related_tests: usize,
        stop_reasons: Vec<String>,
        root: &std::path::Path,
        mut missing: Vec<String>,
    ) -> Self {
        let headline = finding.headline_related_test();
        if headline.is_none() && !finding.related_tests.is_empty() {
            missing.push(finding.missing_related_test_headline());
        }
        Self {
            // 1.1 (#8743): `classification` / `severity` / `confidence` join
            // the packet so an agent holding the packet alone can state the
            // verdict without re-parsing `check --json`.
            version: "1.1",
            tool: "ripr",
            canonical_gap_id: finding.canonical_gap.as_ref().map(|gap| gap.id.clone()),
            probe: ContextPacketProbe {
                id: finding.probe.id.0.clone(),
                family: finding.probe.family.as_str().to_string(),
                delta: finding.probe.delta.as_str().to_string(),
                file: crate::analysis::finding_location_text(root, &finding.probe.location.file),
                line: finding.probe.location.line,
                // #7796 review: the signature is read from the analyzed
                // root's on-disk source, so it is projected only when the
                // finding's recorded source still owns that checkout. A
                // base-deleted/moved/unresolved finding, or a run whose
                // analyzed tree is not the checkout, keeps `None` rather
                // than naming a function that does not belong to the
                // finding.
                owner_signature: match finding.source_currentness {
                    crate::domain::SourceCurrentness::CandidateCurrent => {
                        crate::analysis::owner_call_shape_at_line(
                            root,
                            &finding.probe.location.file,
                            finding.probe.location.line,
                        )
                    }
                    _ => None,
                },
                changed_expression: finding.probe.expression.clone(),
            },
            source_currentness: finding.source_currentness.as_str(),
            base_line: finding.base_line,
            base_file: finding
                .base_file
                .as_deref()
                .map(crate::analysis::stable_source_path_text),
            classification: finding.class.as_str(),
            severity: finding.class.severity(),
            confidence: finding.confidence,
            confidence_basis: crate::domain::basis_entries(
                &finding.confidence_basis,
                finding.language,
            ),
            confidence_why_capped: crate::domain::why_capped_line(
                &finding.confidence_basis,
                finding.language,
            ),
            ripr: ContextPacketRipr {
                reach: finding.ripr.reach.state.as_str().to_string(),
                infect: finding.ripr.infect.state.as_str().to_string(),
                propagate: finding.ripr.propagate.state.as_str().to_string(),
                observe: finding.ripr.reveal.observe.state.as_str().to_string(),
                discriminate: finding.ripr.reveal.discriminate.state.as_str().to_string(),
            },
            related_tests_total: finding.related_tests_total(),
            related_tests: headline
                .into_iter()
                .chain(
                    finding
                        .related_tests
                        .iter()
                        .filter(|row| !headline.is_some_and(|chosen| std::ptr::eq(chosen, *row))),
                )
                .take(max_related_tests)
                .cloned()
                .collect(),
            observed_values: finding.activation.observed_values.clone(),
            missing_discriminators: finding.activation.missing_discriminators.clone(),
            witness: DiagnosticWitness::from_finding(finding),
            missing,
            stop_reasons,
            recommended_next_step: finding.recommended_next_step.clone(),
        }
    }
}

#[cfg(test)]
mod tests;

use crate::analysis::ClassifiedSeam;
#[cfg(test)]
use crate::analysis::SeamGripClassCounts;
use crate::analysis::canonical_gap::canonical_gap_identities;
#[cfg(test)]
use crate::analysis::seams::SeamGripClass;
use crate::analysis_outcome::{AnalysisLimitationKind, AnalysisOutcome, AnalysisOutcomeKind};
use crate::app::CheckOutput;
#[cfg(test)]
use crate::config::{ConfigSeverity, RiprConfig};
use crate::domain::{ExposureClass, Finding, LanguageId, LanguageStatus};
use crate::output::evidence_record::evidence_record_for;
use crate::output::gap_decision_ledger;
use crate::output::suppressions::{
    CheckSuppressionCandidate, SuppressionEntry, apply_check_suppressions,
    exposure_gap_suppression_entries,
};
use std::collections::{BTreeMap, BTreeSet};

use super::model::{
    BADGE_REASON_KEYS, BadgeBasis, BadgeCounts, BadgeKind, BadgePolicy, BadgeScope, BadgeStatus,
    BadgeSummary,
};

/// A refusal badge summary (#7332): the degraded-state convention the
/// badge family already uses for "no honest count exists" (Warn + lightgrey,
/// zeroed counts, named message, explanation in `warnings`) applied to a run
/// that refused before analysis. The typed identity selects the message;
/// the repair route and human diagnostic ride in the first warning.
pub(crate) fn refusal_badge_summary(notice: &crate::core_error::RefusalNotice) -> BadgeSummary {
    refusal_badge_summary_for(notice, BadgeKind::Ripr, BadgeScope::Diff)
}

/// The degraded refusal badge for one badge family (#14499): the `ripr+`
/// and repo-scoped badges refuse with the same message, color and zeroed
/// counts as the diff `ripr` badge, under their own kind and scope.
pub(crate) fn refusal_badge_summary_for(
    notice: &crate::core_error::RefusalNotice,
    kind: BadgeKind,
    scope: BadgeScope,
) -> BadgeSummary {
    let basis = match scope {
        BadgeScope::Diff => BadgeBasis::FindingExposure,
        BadgeScope::Repo => BadgeBasis::CanonicalActionableGap,
    };
    BadgeSummary {
        kind,
        scope,
        basis,
        message: format!("refused: {}", notice.identity),
        status: BadgeStatus::Warn,
        color: "lightgrey",
        counts: BadgeCounts {
            unsuppressed_exposure_gaps: 0,
            unsuppressed_test_efficiency_findings: 0,
            intentional_test_efficiency_findings: 0,
            suppressed_exposure_gaps: 0,
            suppressed_test_efficiency_findings: 0,
            unknowns: 0,
            unknowns_test_efficiency: 0,
            analyzed_findings: 0,
            analyzed_seams: 0,
            analyzed_gap_records: 0,
            analyzed_tests: 0,
        },
        reason_counts: BTreeMap::new(),
        policy: BadgePolicy::default(),
        warnings: vec![format!(
            "run refused: {}; repair route: {}",
            notice.message, notice.repair_route
        )],
        preview_skipped: Vec::new(),
        projection: None,
        analysis_outcome: None,
    }
}

/// Returns the list of language names (e.g. `"typescript"`) that appear in
/// `preview_language_advisories` with `enabled == false`. A non-empty list
/// means preview-language files were detected in the diff but the adapter
/// was NOT enabled, so the result is NOT a clean Rust-grade result and the
/// badge must be downgraded from pass/green to a warn state.
///
/// Returns an empty `Vec` for clean Rust-only diffs (no advisory present)
/// and for diffs where the preview adapter was enabled (`enabled == true`).
fn collect_preview_skipped(output: &CheckOutput) -> Vec<String> {
    output
        .preview_language_advisories
        .iter()
        .filter(|advisory| !advisory.enabled)
        .map(|advisory| advisory.language.clone())
        .collect()
}

/// Returns `(status, color, message)` for the preview-skip downgrade case.
///
/// The caller is responsible for ensuring `preview_skipped` is non-empty
/// before calling this. The message names each skipped language so the
/// badge consumer has an actionable signal without reading full JSON.
fn preview_skip_status_color_message(
    preview_skipped: &[String],
) -> (BadgeStatus, &'static str, String) {
    let names = preview_skipped.join(", ");
    let message = format!("preview-skipped: {names}");
    (BadgeStatus::Warn, "yellow", message)
}

/// Whether the only reason this run is incomplete is that changed
/// preview-language files were not analyzed because their adapter is off.
/// The badge then names those languages (`preview-skipped: <language>`),
/// which says what to enable. Any other limitation keeps the
/// `analysis-incomplete` headline, and so does a changed file of a language
/// this binary was built without: such a preview language gets no advisory
/// and no limitation, so naming only the other one would hide it.
pub(super) fn preview_skip_is_only_gap(output: &CheckOutput) -> bool {
    let Some(outcome) = output.analysis_outcome.as_ref() else {
        return false;
    };
    let skip_details: BTreeSet<String> = output
        .preview_language_advisories
        .iter()
        .filter(|advisory| !advisory.enabled)
        .map(|advisory| advisory.unavailable_adapter_detail())
        .collect();
    // Perl is exempt: it advises whether or not its adapter is compiled in,
    // so the limitation match below already covers it.
    let unadvised_unread_language = output
        .summary
        .changed_files_by_language
        .iter()
        .filter_map(|count| LanguageId::from_wire(&count.language))
        .any(|language| language != LanguageId::Perl && !language.is_available());
    outcome.kind == AnalysisOutcomeKind::PartialWithLimitations
        && !unadvised_unread_language
        && !skip_details.is_empty()
        && outcome
            .limitations
            .iter()
            .filter(|limitation| !limitation.kind.is_advisory_disclosure())
            .all(|limitation| {
                limitation.kind == AnalysisLimitationKind::LanguageAdapterUnavailable
                    && limitation
                        .bounded_detail
                        .as_ref()
                        .is_some_and(|detail| skip_details.contains(detail))
            })
}

/// `preview_skip_is_only_gap` keeps the incoming `preview-skipped` message;
/// status and color are downgraded exactly as for any incomplete outcome.
pub(super) fn apply_analysis_outcome_disclosure(
    source: Option<&AnalysisOutcome>,
    status: BadgeStatus,
    color: &'static str,
    message: String,
    preview_skip_is_only_gap: bool,
) -> (BadgeStatus, &'static str, String, Option<AnalysisOutcome>) {
    let analysis_outcome = source.cloned();
    let Some(outcome) = analysis_outcome.as_ref() else {
        return (status, color, message, None);
    };
    if matches!(
        outcome.kind,
        AnalysisOutcomeKind::NoScope
            | AnalysisOutcomeKind::NoChangedLines
            | AnalysisOutcomeKind::NoBehavioralCandidates
    ) {
        let (status, color) = if status == BadgeStatus::Pass {
            (BadgeStatus::Warn, "yellow")
        } else {
            (status, color)
        };
        return (
            status,
            color,
            format!("no analysis subject: {}", outcome.kind.as_str()),
            analysis_outcome,
        );
    }
    if outcome.kind.is_complete() {
        return (status, color, message, analysis_outcome);
    }

    let final_color = if status == BadgeStatus::Pass {
        "yellow"
    } else {
        color
    };
    (
        if status == BadgeStatus::Fail {
            BadgeStatus::Fail
        } else {
            BadgeStatus::Warn
        },
        final_color,
        if preview_skip_is_only_gap {
            message
        } else {
            format!("analysis-incomplete: {}", outcome.kind.as_str())
        },
        analysis_outcome,
    )
}

/// Preview evidence cannot count against calibrated RIPR 0
/// (`docs/BLOCKING_READINESS.md` Preview Evidence Boundary, RIPR-SPEC-0030).
/// The badge authority is `language_status = preview`, not a language-name
/// table: Python, TypeScript, JavaScript, and Perl share this status today,
/// and a later language keeps the same exclusion until an explicit promotion
/// policy says otherwise.
fn is_preview_evidence(finding: &Finding) -> bool {
    finding.language_status == Some(LanguageStatus::Preview)
}

/// Candidate-actionable unknown Finding classes that may count against
/// calibrated RIPR 0. Preview evidence is counted in `BadgeCounts.unknowns`
/// (native audit) and omitted here (headline).
pub(crate) fn calibrated_unknown_count<'a>(
    findings: impl IntoIterator<Item = &'a Finding>,
) -> usize {
    findings
        .into_iter()
        .filter(|finding| {
            finding.is_candidate_actionable()
                && !is_preview_evidence(finding)
                && matches!(
                    calibrated_ripr_zero_bucket(&finding.class),
                    CalibratedRiprZeroBucket::Unknown
                )
        })
        .count()
}

/// [`calibrated_unknown_count`] over the findings a badge headline may
/// count: an unknown whose changed owner carries `#[mutants::skip]` is
/// withheld from actionable output (#13819), so neither RIPR 0 nor ripr+
/// counts it. The one calculation both badge kinds share.
pub(crate) fn headline_calibrated_unknown_count(output: &CheckOutput) -> usize {
    let owner_withheld: BTreeSet<&str> = output
        .owner_opt_outs
        .iter()
        .map(|opt_out| opt_out.finding_id.as_str())
        .collect();
    calibrated_unknown_count(
        output
            .findings
            .iter()
            .filter(|finding| !owner_withheld.contains(finding.id.as_str())),
    )
}

/// RIPR 0 / ripr+ unknown headline contribution. `calibrated_unknowns` must
/// already exclude preview evidence; `unknowns_test_efficiency` is the
/// seam-native opaque axis and is independent of Finding language status.
pub(crate) fn unknown_headline_contribution(
    calibrated_unknowns: usize,
    unknowns_test_efficiency: usize,
    include_unknowns: bool,
) -> usize {
    if include_unknowns {
        calibrated_unknowns.saturating_add(unknowns_test_efficiency)
    } else {
        0
    }
}

/// Headline bucket for one calibrated finding. Exhaustive over
/// `ExposureClass` so a new variant cannot silently skip both gap and
/// unknown accounting.
fn calibrated_ripr_zero_bucket(class: &ExposureClass) -> CalibratedRiprZeroBucket {
    match class {
        ExposureClass::WeaklyExposed
        | ExposureClass::ReachableUnrevealed
        | ExposureClass::NoStaticPath => CalibratedRiprZeroBucket::ExposureGap,
        ExposureClass::InfectionUnknown
        | ExposureClass::PropagationUnknown
        | ExposureClass::StaticUnknown => CalibratedRiprZeroBucket::Unknown,
        ExposureClass::Exposed => CalibratedRiprZeroBucket::NotHeadline,
    }
}

enum CalibratedRiprZeroBucket {
    ExposureGap,
    Unknown,
    NotHeadline,
}

fn record_related_tests(unique_tests: &mut BTreeSet<(String, String, usize)>, finding: &Finding) {
    for test in &finding.related_tests {
        unique_tests.insert((
            test.file.to_string_lossy().into_owned(),
            test.name.clone(),
            test.line,
        ));
    }
}

/// Builds the `ripr` badge summary from a `CheckOutput`, applying any
/// `kind = "exposure_gap"` suppression whose `finding_id` or root-relative
/// `path`/`static_class` selector matches a currently-counted exposure gap.
/// Implicit badge suppression uses the same matcher as explicit
/// `--suppression-policy` findings for `exposure_gap` rows, so path-glob
/// policy applies consistently across both surfaces. `test_efficiency` rows
/// are omitted here and applied by the dedicated TE matcher; the explicit
/// check-policy inapplicable-kind warning is not copied onto badges (#7760).
/// Expired and unmatched exposure suppressions surface as `warnings` so
/// silently-stale debt cannot keep the badge green. `today` is the ISO date
/// used for expiry comparison.
pub fn ripr_badge_summary_with_suppressions(
    output: &CheckOutput,
    suppressions: &[SuppressionEntry],
    today: &str,
    policy: BadgePolicy,
) -> BadgeSummary {
    let mut calibrated_gap_findings = Vec::new();
    let mut present_gap_findings = Vec::new();
    let mut unknowns = 0usize;
    let mut unique_tests: BTreeSet<(String, String, usize)> = BTreeSet::new();

    for finding in &output.findings {
        // Analyzed-test and analyzed-finding denominators keep every finding,
        // including preview and base-side evidence that the headline omits.
        record_related_tests(&mut unique_tests, finding);
        if !finding.is_candidate_actionable() {
            continue;
        }
        match calibrated_ripr_zero_bucket(&finding.class) {
            CalibratedRiprZeroBucket::ExposureGap => {
                // Presence includes preview evidence so a valid preview
                // suppression is not a stale unmatched selector. Calibrated
                // RIPR 0 counts still exclude it (#6761).
                present_gap_findings.push(finding);
                if !is_preview_evidence(finding) {
                    calibrated_gap_findings.push(finding);
                }
            }
            CalibratedRiprZeroBucket::Unknown => {
                // Native `counts.unknowns` is the schema audit of static
                // unknown Finding classes, including preview. Only the
                // calibrated headline omits preview (#6761 / RIPR-SPEC-0030).
                unknowns += 1;
            }
            CalibratedRiprZeroBucket::NotHeadline => {}
        }
    }

    let exposure_entries = exposure_gap_suppression_entries(suppressions);
    let presence = CheckSuppressionCandidate::for_findings(
        &output.root,
        present_gap_findings,
        &exposure_entries,
    );
    let (suppressed_findings, warnings) =
        apply_check_suppressions(&presence, &exposure_entries, today);
    let calibrated_ids: BTreeSet<&str> = calibrated_gap_findings
        .iter()
        .map(|finding| finding.id.as_str())
        .collect();
    let suppressed = suppressed_findings
        .keys()
        .filter(|id| calibrated_ids.contains(id.as_str()))
        .count();
    // #13819: a gap whose changed owner carries `#[mutants::skip]` is
    // withheld from actionable output, so it is not an unsuppressed gap.
    // An explicit suppression that matches it still wins and counts as
    // suppressed, mirroring `ripr check` where the policy wins.
    let owner_withheld: BTreeSet<&str> = output
        .owner_opt_outs
        .iter()
        .map(|opt_out| opt_out.finding_id.as_str())
        .collect();
    let unsuppressed_exposure_gaps = calibrated_gap_findings
        .iter()
        .filter(|finding| !suppressed_findings.contains_key(finding.id.as_str()))
        .filter(|finding| !owner_withheld.contains(finding.id.as_str()))
        .count();
    let calibrated_unknowns = headline_calibrated_unknown_count(output);

    let counts = BadgeCounts {
        unsuppressed_exposure_gaps,
        unsuppressed_test_efficiency_findings: 0,
        intentional_test_efficiency_findings: 0,
        suppressed_exposure_gaps: suppressed,
        suppressed_test_efficiency_findings: 0,
        unknowns,
        unknowns_test_efficiency: 0,
        analyzed_findings: output.findings.len(),
        analyzed_seams: 0,
        analyzed_gap_records: 0,
        analyzed_tests: unique_tests.len(),
    };

    let mut reason_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for key in BADGE_REASON_KEYS {
        reason_counts.insert(key, 0);
    }

    let headline = counts.unsuppressed_exposure_gaps
        + unknown_headline_contribution(calibrated_unknowns, 0, policy.include_unknowns);
    let (status, color) = badge_status_color(headline, policy.fail_on_nonzero);

    // Check for preview-language files that were detected but NOT analyzed
    // (adapter disabled). When present the badge cannot read as a clean
    // Rust-grade result even if `headline == 0`; downgrade from pass/green
    // to warn/yellow and name the skipped languages in the message so the
    // consumer has an actionable signal without reading full JSON.
    let preview_skipped = collect_preview_skipped(output);
    let (status, color, message) = if !preview_skipped.is_empty() && status == BadgeStatus::Pass {
        // Only downgrade from Pass; if there are already real findings the
        // headline already reflects non-pass, and we just annotate the skip.
        let (ds, dc, dm) = preview_skip_status_color_message(&preview_skipped);
        (ds, dc, dm)
    } else if !preview_skipped.is_empty() {
        // Already not pass (there are real findings). Keep existing
        // status/color but override message to name the skip.
        let (_, _, dm) = preview_skip_status_color_message(&preview_skipped);
        (status, color, dm)
    } else {
        (status, color, headline.to_string())
    };
    let (final_status, final_color, final_message, analysis_outcome) =
        apply_analysis_outcome_disclosure(
            output.analysis_outcome.as_ref(),
            status,
            color,
            message,
            preview_skip_is_only_gap(output),
        );

    BadgeSummary {
        kind: BadgeKind::Ripr,
        scope: BadgeScope::Diff,
        basis: BadgeBasis::FindingExposure,
        message: final_message,
        status: final_status,
        color: final_color,
        counts,
        reason_counts,
        policy,
        warnings,
        preview_skipped,
        projection: None,
        analysis_outcome,
    }
}

/// Convenience wrapper: builds the `ripr` badge with no suppressions.
/// Equivalent to calling [`ripr_badge_summary_with_suppressions`] with
/// an empty slice. Test-only since production callers always go through
/// [`crate::app::render_check`] which threads the loaded suppressions.
#[cfg(test)]
pub fn ripr_badge_summary(output: &CheckOutput, policy: BadgePolicy) -> BadgeSummary {
    ripr_badge_summary_with_suppressions(output, &[], "", policy)
}

/// Builds the repo-scoped `ripr` badge summary from classified seams.
///
/// This is the seam-native badge path used by public repo badges. It counts
/// configured-visible headline-eligible seam classes as unresolved gaps,
/// keeps opaque seams in the `unknowns` bucket, and omits classes configured
/// as `off` from both the headline and visible count buckets.
#[cfg(test)]
pub(crate) fn ripr_seam_badge_summary(
    classified: &[ClassifiedSeam],
    config: &RiprConfig,
    policy: BadgePolicy,
) -> BadgeSummary {
    let mut counts = SeamGripClassCounts::new(classified.len());
    for entry in classified {
        counts.increment(entry.class);
    }
    ripr_seam_badge_summary_from_counts(&counts, config, policy)
}

/// Builds the repo-scoped `ripr` badge summary from compact seam grip
/// class counts.
#[cfg(test)]
pub(crate) fn ripr_seam_badge_summary_from_counts(
    class_counts: &SeamGripClassCounts,
    config: &RiprConfig,
    policy: BadgePolicy,
) -> BadgeSummary {
    let mut unresolved = 0usize;
    let mut suppressed = 0usize;
    let mut unknowns = 0usize;

    for class in SeamGripClass::ALL {
        let count = class_counts.count_for(class);
        if count == 0 || config.severity().for_seam(class) == ConfigSeverity::Off {
            continue;
        }
        if class.is_headline_eligible() {
            unresolved += count;
        } else if class == SeamGripClass::Suppressed {
            suppressed += count;
        } else if class == SeamGripClass::Opaque {
            unknowns += count;
        }
    }

    let counts = BadgeCounts {
        unsuppressed_exposure_gaps: unresolved,
        unsuppressed_test_efficiency_findings: 0,
        intentional_test_efficiency_findings: 0,
        suppressed_exposure_gaps: suppressed,
        suppressed_test_efficiency_findings: 0,
        unknowns,
        unknowns_test_efficiency: 0,
        analyzed_findings: 0,
        analyzed_seams: class_counts.analyzed_seams(),
        analyzed_gap_records: 0,
        analyzed_tests: 0,
    };

    let mut reason_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for key in BADGE_REASON_KEYS {
        reason_counts.insert(key, 0);
    }

    let headline = counts.unsuppressed_exposure_gaps
        + unknown_headline_contribution(counts.unknowns, 0, policy.include_unknowns);
    let (status, color) = badge_status_color(headline, policy.fail_on_nonzero);

    BadgeSummary {
        kind: BadgeKind::Ripr,
        scope: BadgeScope::Repo,
        basis: BadgeBasis::SeamNative,
        message: headline.to_string(),
        status,
        color,
        counts,
        reason_counts,
        policy,
        warnings: Vec::new(),
        preview_skipped: Vec::new(),
        projection: None,
        analysis_outcome: None,
    }
}

/// Builds the repo-scoped public `ripr` badge summary from unresolved
/// actionable canonical gaps.
///
/// This is the public badge path. It intentionally does not count raw seams,
/// raw findings, static limitations without actionability, no-action records,
/// or preview evidence. Seam-native inventory remains available through
/// `ripr_seam_badge_summary_from_counts` and repo exposure reports.
#[cfg(test)]
pub(crate) fn ripr_canonical_actionable_gap_badge_summary(
    classified: &[ClassifiedSeam],
    policy: BadgePolicy,
) -> BadgeSummary {
    ripr_canonical_actionable_gap_badge_summary_with_suppressed(
        classified,
        &BTreeSet::new(),
        policy,
    )
}

/// [`ripr_canonical_actionable_gap_badge_summary`] with the seam ids the
/// suppressions manifest accepts (#20382). A canonical gap counts as
/// suppressed only when every actionable seam behind it is: one that is not
/// still needs a test.
pub(crate) fn ripr_canonical_actionable_gap_badge_summary_with_suppressed(
    classified: &[ClassifiedSeam],
    suppressed_seams: &BTreeSet<String>,
    policy: BadgePolicy,
) -> BadgeSummary {
    let canonical_gaps = canonical_gap_identities(classified);
    let mut actionable_gap_ids = BTreeSet::new();
    let mut suppressed_gap_ids = BTreeSet::new();

    for entry in classified {
        let Some(canonical_gap) = canonical_gaps.get(entry.seam.id()) else {
            continue;
        };
        let record = evidence_record_for(entry, Some(canonical_gap));
        let item = record.canonical_item;
        if item.gap_state == "actionable"
            && item.repair_route.is_some()
            && item.verify_command.is_some()
            && let Some(id) = item.canonical_gap_id
        {
            if suppressed_seams.contains(entry.seam.id().as_str()) {
                suppressed_gap_ids.insert(id);
            } else {
                actionable_gap_ids.insert(id);
            }
        }
    }

    let counts = BadgeCounts {
        unsuppressed_exposure_gaps: actionable_gap_ids.len(),
        unsuppressed_test_efficiency_findings: 0,
        intentional_test_efficiency_findings: 0,
        suppressed_exposure_gaps: suppressed_gap_ids.difference(&actionable_gap_ids).count(),
        suppressed_test_efficiency_findings: 0,
        unknowns: 0,
        unknowns_test_efficiency: 0,
        analyzed_findings: 0,
        analyzed_seams: classified.len(),
        analyzed_gap_records: canonical_gaps
            .values()
            .map(|gap| gap.id.as_str())
            .collect::<BTreeSet<_>>()
            .len(),
        analyzed_tests: 0,
    };

    let mut reason_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for key in BADGE_REASON_KEYS {
        reason_counts.insert(key, 0);
    }

    let headline = counts.unsuppressed_exposure_gaps
        + unknown_headline_contribution(counts.unknowns, 0, policy.include_unknowns);
    let (status, color) = badge_status_color(headline, policy.fail_on_nonzero);

    BadgeSummary {
        kind: BadgeKind::Ripr,
        scope: BadgeScope::Repo,
        basis: BadgeBasis::CanonicalActionableGap,
        message: headline.to_string(),
        status,
        color,
        counts,
        reason_counts,
        policy,
        warnings: Vec::new(),
        preview_skipped: Vec::new(),
        projection: None,
        analysis_outcome: None,
    }
}

/// Builds a repo-scoped badge summary from explicit GapRecord projection
/// targets. This path is opt-in: normal repo badges keep using seam-native
/// counts unless a caller supplies a gap decision ledger.
pub(crate) fn repo_gap_ledger_badge_summary_from_json(
    text: &str,
    kind: BadgeKind,
    policy: BadgePolicy,
) -> Result<BadgeSummary, String> {
    let records = gap_decision_ledger::parse_gap_records_json(text)?;
    let projection = match kind {
        BadgeKind::Ripr => "ripr_zero_count",
        BadgeKind::RiprPlus => "ripr_plus_count",
    };
    let target_count = records
        .iter()
        .filter(|record| gap_decision_ledger::projection_eligible(record, projection))
        .count();
    let (status, color) = badge_status_color(target_count, policy.fail_on_nonzero);

    let counts = BadgeCounts {
        unsuppressed_exposure_gaps: target_count,
        unsuppressed_test_efficiency_findings: 0,
        intentional_test_efficiency_findings: 0,
        suppressed_exposure_gaps: 0,
        suppressed_test_efficiency_findings: 0,
        unknowns: 0,
        unknowns_test_efficiency: 0,
        analyzed_findings: 0,
        analyzed_seams: 0,
        analyzed_gap_records: records.len(),
        analyzed_tests: 0,
    };

    let mut reason_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for key in BADGE_REASON_KEYS {
        reason_counts.insert(key, 0);
    }

    Ok(BadgeSummary {
        kind,
        scope: BadgeScope::Repo,
        basis: BadgeBasis::GapDecisionLedger,
        message: target_count.to_string(),
        status,
        color,
        counts,
        reason_counts,
        policy,
        warnings: Vec::new(),
        preview_skipped: Vec::new(),
        projection: None,
        analysis_outcome: None,
    })
}

pub(super) fn badge_status_color(
    count: usize,
    fail_on_nonzero: bool,
) -> (BadgeStatus, &'static str) {
    if fail_on_nonzero && count > 0 {
        return (BadgeStatus::Fail, "red");
    }
    match count {
        0 => (BadgeStatus::Pass, "brightgreen"),
        1..=3 => (BadgeStatus::Warn, "yellow"),
        _ => (BadgeStatus::Warn, "orange"),
    }
}

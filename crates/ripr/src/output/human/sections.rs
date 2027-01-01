use crate::config::RiprConfig;
use crate::domain::{
    ExposureClass, Finding, LanguageId, LanguageStatus, MISSING_DISCRIMINATOR_VALUE_PREFIX,
    ProbeFamily, RelatedTestMiss, RiprEvidence, StageState,
};
use crate::output::agent_seam_packets::{
    allowed_edit_surface_for_gap_route, gap_record_packet_do_not_do,
    validate_agent_gap_record_packet,
};
use crate::output::finding_severity::is_callee_only_reach;
pub(in crate::output::human) use crate::output::finding_severity::reach_claim_is_unsupported;
use crate::output::next_step::reconcile_next_step;
use crate::output::path::display_path;
use crate::output::perl_gap_record_projection::perl_preview_projection_for;
use crate::output::preview_actionability::{
    PreviewActionability, PreviewRawEvidenceRef, preview_actionability_for,
};
use crate::output::preview_card_projection::{
    PREVIEW_RECEIPT_STATUS, PREVIEW_VERIFY_STATUS, PreviewCardProjection, PreviewCardRawEvidenceRef,
};
use crate::output::python_repair_card::{
    NO_VERIFIED_COMMAND, PythonRepairCard, manual_python_raw, one_line_command, python_repair_card,
    rooted_pytest_action,
};
use crate::output::typescript_packet_projection::typescript_gap_record_for;
use crate::output::typescript_preview_card::{
    TypeScriptPreviewCard, bun_cross_language_advisory_packet, stable_byte_proof_mode,
    typescript_input_gap, typescript_preview_card,
};
use std::path::Path;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::evidence_lines::{
    JsonPointerWording, evidence_path_lines, restates_no_static_path_evidence, weakness_lines,
};
use super::{is_wrappable_advisory_prose, wrap_human_prose};

const TYPED_STATIC_LIMITATION_PREFIX: &str = "Typed static limitation (";

/// #7756: trailing-period rule for the human render — a labelled field line
/// (`  Label: value`) or a list-item value carries no trailing period;
/// free-standing prose sentences keep theirs. Applied at the emit boundary so
/// producer strings stay unchanged for the machine surfaces.
///
/// Only a single terminal period is stripped: a value ending in an ellipsis
/// ("TypeScript preview advisory: ...") or an abbreviation keeps its dots.
pub(super) fn trim_field_period(value: &str) -> &str {
    // A lone `.` after a space or slash is a path (`typescript_package_root: .`,
    // the repository root), not a sentence period (#17783).
    if value.ends_with('.')
        && !value.ends_with("..")
        && !value.ends_with(" .")
        && !value.ends_with("/.")
    {
        value.strip_suffix('.').unwrap_or(value)
    } else {
        value
    }
}

/// #7755: field label for the finding's next-step line. Producer text that
/// opens with its own "Label:" prefix stacked under "Next step: " reads as a
/// parse error ("Next step: TypeScript preview advisory: ..."), so a value
/// carrying a short leading label renders with a dash; plain text keeps the
/// colon.
/// The full first-run Evidence legend (#9373, #10481). `check` records the
/// first-run marker only when a render contains this whole block, so a header
/// that merely echoes one legend line cannot count as a displayed legend.
pub(crate) const HUMAN_EVIDENCE_LEGEND: &str = concat!(
    "    Stages (static evidence): reach = test path to changed owner; infection = inputs can activate change;\n",
    "      propagation = changed effect reaches output; observation = related test/assertion evidence;\n",
    "      assertion = a test assertion tells intended from wrong behavior\n",
    "    States: yes = evidence found; weak = partial evidence; no = evidence not found; unknown/opaque = analysis limited;\n",
    "      missing = a needed test input or assertion is absent; not established = assertion unconfirmed; not applicable = stage unused\n",
    "    Summary terms: changed behavior = one change point ripr checked; appear noticed by tests = a test appears to notice the change;\n",
    "      partly noticed = tests appear to notice it only partly; reached but not noticed = linked to a test, but nothing appears to notice;\n",
    "      both can rest on a test link ripr could not confirm; the reach stage says which;\n",
    "      no test path = no test path found; unclear = analysis limited, not a verdict;\n",
    "      found = listed for review; suppressed by your settings = hidden by your suppression policy;\n",
    "      base-side = evidence from the old code, not an edit target; candidate line = changed line ripr considers\n",
);

/// #18905: static limitations that name why a test's call path to the owner
/// is unresolved. Their own `Next:` replaces the generic
/// `transitive_reach_unresolved` line; any other limitation keeps it.
fn is_reach_limitation(kind: &crate::domain::StaticLimitKind) -> bool {
    use crate::domain::StaticLimitKind;
    matches!(
        kind,
        StaticLimitKind::RustTransitiveReachUnresolved
            | StaticLimitKind::RustIntegrationPublicApiPathUnresolved
            | StaticLimitKind::RustTraitDispatchUnresolved
            | StaticLimitKind::RustMacroReachUnresolved
            | StaticLimitKind::RustMacroWrappedTestCallUnresolved
            | StaticLimitKind::RustSubprocessBinaryReachUnresolved
            | StaticLimitKind::PythonTransitiveReachUnresolved
    )
}

/// Printed under a related test whose assertion ripr could not tie to the
/// change: neither a gap nor coverage is established, and running that test on
/// both versions decides. ripr does not run it, so the line cannot assume that
/// it passes now, and it does not say what two equal runs mean.
const SETTLE_STEP: &str = "  To settle it: run that test, undo only this change and run it again; if only the second run fails its assertion, the test already covers the change\n";

fn next_step_prefix(step: &str) -> &'static str {
    const NEXT_STEP_PREFIX: &str = "  Next step: ";
    const NEXT_STEP_NESTED_PREFIX: &str = "  Next step — ";
    // A leading producer label never runs past ~35 characters
    // ("TypeScript preview advisory:" ends at 27, "Static limit
    // `unsupported_syntax`:" at 33); a mid-sentence colon at 40+ is prose,
    // not a label, and keeps the colon form.
    const NESTED_LABEL_MAX: usize = 40;
    match step.find(": ") {
        Some(idx) if idx <= NESTED_LABEL_MAX => NEXT_STEP_NESTED_PREFIX,
        _ => NEXT_STEP_PREFIX,
    }
}

/// #20589: the check screen already says that no repair starts for a preview
/// finding, and why, so its instruction stops where the instruction ends. A
/// tail that names its own cause stays. JSON, SARIF and `human-full` print the
/// producer's whole sentence.
fn without_packet_refusal(step: &str) -> String {
    const REFUSAL: &str = " no actionable repair packet is emitted";
    const NO_CAUSE: &str = " until verify, receipt, and edit-boundary fields are available";
    let text = step.trim_end().trim_end_matches('.');
    text.strip_suffix(NO_CAUSE)
        .unwrap_or(text)
        .strip_suffix(REFUSAL)
        .and_then(|head| head.strip_suffix(';').or_else(|| head.strip_suffix(" and")))
        .map_or_else(|| step.to_string(), str::to_string)
}

/// The severity word the human finding renderer prints: the shared effective
/// severity (#9004 base-side, #15336 unsupported reach), the same level
/// GitHub annotations and SARIF use (#17756). It applies wherever this human
/// finding renderer runs, `check` and `explain` alike, so one finding never
/// changes severity between the two.
fn display_severity(finding: &Finding, config: &RiprConfig) -> &'static str {
    crate::output::finding_severity::effective_finding_severity(finding, config).as_str()
}

/// Plain name for what kind of change a finding covers (#10691). A display
/// mapping over the producer-owned family; it decides nothing.
fn plain_change_type(family: &ProbeFamily) -> &'static str {
    match family {
        ProbeFamily::Predicate => "a condition or comparison changed",
        ProbeFamily::ReturnValue => "a returned value changed",
        ProbeFamily::ErrorPath => "error handling changed",
        // `call_deletion` names the probe ripr runs on a changed line that
        // makes a call (would a test notice if the call were gone?), not the
        // diff's edit: the call itself may be added, changed, removed, or
        // untouched beside the edit (`f(x) > 0` -> `f(x) > 1`) (#15271).
        ProbeFamily::CallDeletion => "a line that makes a call changed",
        ProbeFamily::FieldConstruction => "a constructed field changed",
        ProbeFamily::SideEffect => "a side effect changed",
        ProbeFamily::MatchArm => "a match arm changed",
        ProbeFamily::StaticUnknown => "a change ripr could not classify",
    }
}

fn plain_delta(delta: &crate::domain::DeltaKind) -> &'static str {
    match delta {
        crate::domain::DeltaKind::Value => "changes a computed value",
        crate::domain::DeltaKind::Control => "changes which code path runs",
        crate::domain::DeltaKind::Effect => "changes a side effect",
        crate::domain::DeltaKind::Unknown => "kind of change not determined",
    }
}

/// #15320: the digest's analyzer-limit value and `Why` hint for a changed arm
/// whose match input is computed inside its owner.
const COMPUTED_ARM_INPUT_LIMIT_LINE: &str = "which arm a test's inputs select is not established: the match input is computed inside the owner";
const COMPUTED_ARM_INPUT_HINT: &str = "a related test already asserts an exact value on the owner, but ripr cannot tell which arm its inputs select";

fn is_computed_arm_input(finding: &Finding) -> bool {
    finding.static_limit_kind == Some(crate::domain::StaticLimitKind::RustComputedArmInput)
}

/// The digest label for the first missing entry: an observed advisory
/// check, the analyzer naming what it could not bind, or a missing check.
fn digest_missing_label(finding: &Finding, missing: &str) -> &'static str {
    // #11481: the Rust adapter puts the named helper-path limitation in
    // `missing` when it cannot establish a private helper's reach.
    let infection_reach_limit = finding.class == ExposureClass::InfectionUnknown
        && finding.ripr.reach.state == StageState::Weak
        && finding
            .stop_reasons
            .contains(&crate::domain::StopReason::TransitiveReachUnresolved)
        && finding
            .static_limit_kind
            .is_some_and(|limit| missing == limit.describe());
    if finding.class == ExposureClass::Exposed {
        "Check (observed, advisory)"
    } else if is_computed_arm_input(finding) && finding.activation.missing_discriminators.is_empty()
    {
        // #15320: no assertion is missing; the arm selection is unknown.
        "Analyzer limit"
    } else if missing.starts_with(TYPED_STATIC_LIMITATION_PREFIX)
        || finding
            .confidence_basis
            .contains(&crate::domain::ConfidenceCap::BoundaryInputNotEstablished)
        || ((matches!(
            finding.class,
            ExposureClass::PropagationUnknown | ExposureClass::StaticUnknown
        ) || infection_reach_limit
            || crate::output::next_step::partial_reach_search(finding)
            || untraced_reach_weak_finding(finding))
            && finding.activation.missing_discriminators.is_empty())
    {
        "Analyzer limit"
    } else {
        "Missing check"
    }
}

/// Whether the digest prints this finding's missing entry under the
/// "Missing check" label (not as an observed check or an analyzer limit).
/// #19532: the no-repair-card reason must not deny a check this line names.
/// The label may carry a "(1 of N)" window suffix when the full form lists
/// several weakness entries; that line still names a missing check.
pub(super) fn digest_prints_missing_check(finding: &Finding) -> bool {
    digest_missing_entry(finding).is_some_and(|(label, _)| label.starts_with("Missing check"))
}

/// Whether the digest calls this finding's missing entry an analyzer limit.
/// #20248: a `Hidden:` row for such a finding is not written as a test gap.
pub(super) fn digest_names_analyzer_limit(finding: &Finding) -> bool {
    digest_missing_entry(finding).is_some_and(|(label, _)| label == "Analyzer limit")
}

/// The test file the producer suggests for this finding's repair, if any.
pub(super) fn suggested_test_file(finding: &Finding) -> Option<&str> {
    repair_placement_from_evidence(finding).map(|placement| placement.test_file)
}

/// The digest's one missing-evidence line as `(label, value)`.
pub(super) fn digest_missing_entry(finding: &Finding) -> Option<(String, String)> {
    // #9033: the digest names the first entry the full form's Weakness list
    // would also show, so a one-line pointer never names an entry that
    // `--format human-full` dropped as a restatement of its Evidence block.
    let missing = finding
        .missing
        .iter()
        .find(|missing| !restates_no_static_path_evidence(finding, missing))?;
    // #2273: preview-language classifiers record an observation rationale
    // (not a missing discriminator) in this field for `exposed` findings;
    // label it as observed advisory evidence so the header does not
    // contradict the machine state. Rust `exposed` findings never carry a
    // `missing` entry, so this switch only affects advisory preview output.
    // #3317 follow-up: the unknown-class `missing` entry is
    // analyzer-limitation prose ("No clear propagation path…"), not a
    // discriminator a test could supply. Label it as the limitation it
    // is when no real discriminator is missing; keep the
    // discriminator label whenever one exists.
    // #7071: a weak finding whose reach witness ripr could not trace
    // carries the limit's prose here, not a discriminator.
    // A typed static limitation is the analyzer naming what it could not
    // bind, never an assertion a test could add.
    let label = digest_missing_label(finding, missing);
    // `decision.rs` builds these entries as `Missing check value:
    // <value>`, which restates the label the renderer is about to print:
    // `Missing check: Missing check value: X`. Print the
    // value alone. Entries that are not value-shaped ("No strong
    // discriminator was detected") carry no such prefix and are unchanged.
    // `evidence_lines.rs` strips the same prefix for the same reason.
    let missing = missing
        .strip_prefix(MISSING_DISCRIMINATOR_VALUE_PREFIX)
        .unwrap_or(missing);
    let missing = &if is_computed_arm_input(finding) && label == "Analyzer limit" {
        COMPUTED_ARM_INPUT_LIMIT_LINE.to_string()
    } else {
        super::evidence_lines::plain_default_missing_for(
            finding,
            &super::evidence_lines::plain_internal_wording(missing),
        )
    };
    // #4320: the digest renders one entry while the exhaustive form's
    // Weakness section may carry several; disclose the window the same way
    // the evidence window below does, so the reader knows more
    // missing-discriminator evidence exists in `--format human-full`.
    let total_weakness_entries = weakness_lines(finding).len();
    let label = if label == "Missing check" && total_weakness_entries > 1 {
        format!("Missing check (1 of {total_weakness_entries})")
    } else {
        label.to_string()
    };
    // #4323 parity: this prose names what is missing and why, and it ends
    // with the operative classification — a hard `one_line` cut drops that
    // tail silently (the old clipped card ended "but helper-derived…"
    // with no pointer to the rest). Wrap like the next-step and
    // not-credited lines instead of truncating; `--format human-full`
    // keeps the same text in its Weakness section.
    let plain_missing = if missing == "No strong discriminator was detected" {
        "No strong check was detected"
    } else {
        missing.as_str()
    };
    let value = trim_field_period(
        &plain_missing
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    )
    .to_string();
    // A Python limit's producer label already names the limit, so
    // `Analyzer limit: Analysis limit (imports not followed): ...` would say
    // it twice; keep the plain words once.
    let value = if label == "Analyzer limit" {
        value
            .strip_prefix("Analysis limit (")
            .and_then(|rest| rest.split_once("): "))
            .map_or(value.clone(), |(limit, detail)| {
                format!("{limit}; {detail}")
            })
    } else {
        value
    };
    Some((label, value))
}

/// The plain-language `Why <class>: <reason>` line for a finding, shared by
/// the check digest and the `ripr explain` verdict so both give the same
/// reason in the same words. `None` when no hint applies or the digest's own
/// `Analyzer limit` line already states the reason.
pub(super) fn why_class_line(finding: &Finding) -> Option<String> {
    if crate::output::python_repair_card::python_missing_activation_input(finding).is_some() {
        return Some(format!(
            "Why {}: {}",
            finding.class.plain_label(),
            trim_field_period(&finding.ripr.infect.summary)
        ));
    }
    if finding.class == ExposureClass::StaticUnknown
        && finding.static_limit_kind
            == Some(crate::domain::StaticLimitKind::TypescriptWorkspaceDiscoveryTruncated)
    {
        let reach = &finding.ripr.reach;
        let reason = if reach.state == StageState::Unknown && !reach.summary.is_empty() {
            reach.summary.as_str()
        } else {
            "TypeScript workspace discovery stopped at its scan limit before it finished looking for tests"
        };
        return Some(format!("Why {}: {reason}", finding.class.plain_label()));
    }
    let refused_macro = refused_assertion_macro(finding);
    // #11519: an owner reached without a placeable call prints an `Analyzer
    // limit` line and a Next step that already say why ripr could not
    // decide; the generic "could not determine a static exposure state"
    // hint restates them and spends a line of the first-view read budget.
    // Specific hints (unresolved fixture, guard refusal) are never dropped.
    let limit_names_the_reason = finding.class == ExposureClass::StaticUnknown
        && finding.static_limit_kind
            == Some(crate::domain::StaticLimitKind::RustIndirectOwnerCallUnresolved)
        && finding
            .missing
            .iter()
            .find(|missing| !restates_no_static_path_evidence(finding, missing))
            .is_some_and(|missing| digest_missing_label(finding, missing) == "Analyzer limit");
    let digest_missing = digest_missing_entry(finding);
    // #14308: an `Analyzer limit` line that repeats the Why hint word for
    // word states the fact once; the hint is dropped, the limit line stays.
    let limit_restates_hint = |hint: &str| {
        digest_missing.as_ref().is_some_and(|(label, value)| {
            label == "Analyzer limit" && restates_digest_fact(hint, value)
        })
    };
    is_computed_arm_input(finding)
        .then(|| COMPUTED_ARM_INPUT_HINT.to_string())
        .or_else(|| {
            finding
                .confidence_basis
                .contains(&crate::domain::ConfidenceCap::BoundaryInputNotEstablished)
                .then(|| {
                    crate::domain::ConfidenceCap::BoundaryInputNotEstablished
                        .summary(finding.language)
                })
        })
        .or_else(|| unresolved_fixture_hint(finding))
        .or_else(|| {
            typescript_input_gap(finding).map(|input| trim_field_period(input.reason()).to_string())
        })
        .or_else(|| crate::domain::guard_refusal_digest_classification_hint(finding))
        .or_else(|| {
            untraced_reach_no_path_finding(finding).then(|| UNTRACED_REACH_NO_PATH_HINT.to_string())
        })
        .or_else(|| {
            classification_hint(&finding.class, &finding.ripr, refused_macro)
                .map(|hint| {
                    // "does not observe" is a reading ripr did not make when
                    // it could not follow the test's own check (#20570).
                    if hint == crate::output::gap_vocabulary::MISSING_DISCRIMINATOR_SENTENCE
                        && crate::output::gap_vocabulary::existing_check_unread(finding)
                    {
                        crate::output::gap_vocabulary::EXISTING_CHECK_UNREAD_SENTENCE.to_string()
                    } else {
                        hint
                    }
                })
                .filter(|_| !limit_names_the_reason)
        })
        .filter(|hint| !limit_restates_hint(hint))
        .map(|hint| format!("Why {}: {hint}", finding.class.plain_label()))
}

/// Two digest values state the same fact: equal after collapsing whitespace,
/// dropping one terminal period and ignoring ASCII case.
fn restates_digest_fact(left: &str, right: &str) -> bool {
    let normalize = |value: &str| {
        trim_field_period(&value.split_whitespace().collect::<Vec<_>>().join(" "))
            .to_ascii_lowercase()
    };
    normalize(left) == normalize(right)
}

/// The full Evidence legend to print once above `Start here:`, or `None`
/// when the run keeps only the pointer line (later runs, #10481). `check`
/// records its first-run marker only when this block rendered, so a hidden
/// legend is never recorded as displayed.
pub(crate) fn evidence_legend_block(config: &RiprConfig) -> Option<&'static str> {
    (config.reports().human_legend() == crate::config::HumanLegend::Full)
        .then_some(HUMAN_EVIDENCE_LEGEND)
}

pub(crate) fn render_finding_digest_with_config(
    finding: &Finding,
    config: &RiprConfig,
    root: &Path,
    findings: &[Finding],
) -> String {
    name_finding_language(
        finding,
        render_finding_digest_block(finding, config, root, findings),
    )
}

/// `findings` is the whole report: the changed statement of `finding` may
/// continue on lines that are findings of their own.
fn render_finding_digest_block(
    finding: &Finding,
    config: &RiprConfig,
    root: &Path,
    findings: &[Finding],
) -> String {
    let mut out = String::new();
    let severity = display_severity(finding, config);
    out.push_str(&format!(
        "  File: {}:{}\n",
        crate::output::path::human_location_text(root, &finding.probe.location.file),
        super::triage::finding_line_text(finding)
    ));
    if should_render_language_metadata(finding) {
        if let Some(language) = finding.language {
            out.push_str(&format!("  Language: {}\n", language.as_str()));
        }
        if let Some(status) = finding.language_status {
            out.push_str(&format!("  Language status: {}\n", status.as_str()));
        }
    }
    out.push_str(&format!(
        "  Static exposure: {}severity: {}, confidence {:.2})\n",
        finding.class.human_lead(),
        severity,
        finding.confidence
    ));
    if let Some(line) = crate::domain::why_capped_line(&finding.confidence_basis, finding.language)
    {
        out.push_str(&format!("  {line}\n"));
    }
    // #2614: add a brief classification hint so the digest reader understands
    // WHY the finding is at this class without reading the full form.
    let digest_missing = digest_missing_entry(finding);
    if let Some(line) = why_class_line(finding) {
        out.push_str(&format!("  {line}\n"));
    }
    // The refusal names a file and a blocker; a cut would drop the blocker,
    // so it wraps like the next step instead of truncating.
    if let Some(refusal) = evidence_value(finding, crate::domain::ASSERTION_NOT_CREDITED_PREFIX) {
        const NOT_CREDITED_PREFIX: &str = "  Not credited: ";
        let collapsed = refusal.split_whitespace().collect::<Vec<_>>().join(" ");
        if NOT_CREDITED_PREFIX.chars().count() + collapsed.chars().count() <= LINE_BUDGET {
            out.push_str(&format!("{NOT_CREDITED_PREFIX}{collapsed}\n"));
        } else {
            out.push_str(&wrap_human_prose(&collapsed, NOT_CREDITED_PREFIX, "    "));
            out.push('\n');
        }
    }
    // #17796: the shared accessor, so a TypeScript preview gap id that check
    // JSON, SARIF and GitHub name is printed here too.
    if let Some(gap_id) =
        crate::output::typescript_packet_projection::finding_canonical_gap_id(finding)
    {
        out.push_str(&format!(
            "  Gap ID (for scripts): {}\n",
            crate::output::human::cap_rendered_identity(&gap_id)
        ));
    }
    let changed = finding
        .probe
        .after
        .as_deref()
        .or(finding.probe.before.as_deref())
        .unwrap_or(&finding.probe.expression);
    let changed = crate::output::flow_sink_line::with_arm_result(finding, changed);
    let changed = evidence_value(finding, crate::domain::TYPESCRIPT_DEFAULT_CONTEXT_PREFIX)
        .unwrap_or(&changed);
    match changed_statement::whole_statement(finding, changed, findings) {
        Some((first, last, statement)) => out.push_str(&format!(
            "  Changed behavior (lines {first}-{last}): {}\n",
            one_line(&statement)
        )),
        None => out.push_str(&format!("  Changed behavior: {}\n", one_line(changed))),
    }
    if let Some((label, value)) = &digest_missing {
        let prefix = format!("  {label}: ");
        if prefix.chars().count() + value.chars().count() <= LINE_BUDGET {
            out.push_str(&format!("{prefix}{value}\n"));
        } else {
            out.push_str(&wrap_human_prose(value, &prefix, "    "));
            out.push('\n');
        }
    }
    if let Some(test) = crate::output::related_test_miss::headline_related_test_for_finding(finding)
        .map(|headline| named_test::named_by_the_action(finding).unwrap_or(headline))
    {
        // #4320: the digest shows only the first related-test row; carry the
        // total so the reader knows how much reaching-test evidence exists
        // (the evidence window in the full form discloses the same bound).
        // #6807: that total is matched related-test rows (one assertion, plus
        // examined-miss rows), not distinct tests. Name the unit so a packed
        // finding with 81 rows cannot read as 81 tests.
        let related_tests_total = finding.related_tests_total();
        let label = if related_tests_total > 1 {
            format!("Related test (1 of {related_tests_total} matched rows)")
        } else {
            "Related test".to_string()
        };
        // #5344: say why the named test misses, so the reader can open it
        // and disagree without re-deriving the analysis. Borrow the typed
        // refusal only when it names this headline row (#6541).
        let why = (matches!(
            test.miss,
            Some(
                RelatedTestMiss::AssertionNotCredited
                    | RelatedTestMiss::AssertionInert
                    | RelatedTestMiss::AssertionAdmissionUnproven
            )
        )
        .then(|| {
            let entry = crate::domain::assertion_not_credited_entry_for_test(
                &finding.evidence,
                &test.name,
            )?;
            let body = entry.strip_prefix(crate::domain::ASSERTION_NOT_CREDITED_PREFIX)?;
            let reason = body.rsplit_once(": ").map(|(_, reason)| reason.trim())?;
            crate::domain::guard_refusal_kind(reason)?;
            Some(format!(" ({entry})"))
        })
        .flatten())
        .or_else(|| {
            crate::output::related_test_miss::related_test_miss_reason(test, &finding.probe.family)
                .map(|why| format!(" ({why})"))
        })
        .unwrap_or_default();
        out.push_str(&format!(
            "  {label}: {}:{} {}{why}\n",
            crate::output::path::prose_path_text(&display_path(&test.file)),
            test.line,
            // A test title is repository text: it stays on this row (#17514).
            crate::output::path::prose_path_text(&test.name)
        ));
        // #21212: an unknown the reader can settle by running one test.
        if test.miss == Some(RelatedTestMiss::ObservationUnconfirmed) {
            out.push_str(SETTLE_STEP);
        }
    } else if !finding.related_tests.is_empty() {
        out.push_str(&format!("  {}\n", finding.missing_related_test_headline()));
    }
    if let Some(placement) = repair_placement_from_evidence(finding) {
        out.push_str(&format!("  Suggested test file: {}\n", placement.test_file));
        let label = match crate::output::python_repair_card::python_new_test_beside(finding) {
            Some(_) => "Add a new test beside",
            None => "Suggested test",
        };
        out.push_str(&format!("  {label}: {}\n", placement.test_name));
        if let Some(node_id) = placement.test_node_id {
            out.push_str(&format!("  Test node: {node_id}\n"));
        }
        push_project_pytest_forms(&mut out, finding, root);
        if let Some(action) = rooted_pytest_action(finding, root) {
            out.push_str(&format!("  Verify command (Bash): {action}\n"));
            out.push_str(&format!(
                "  Verify confidence: {}\n",
                placement.verify_confidence
            ));
        } else if let Some(raw) = manual_python_raw(finding) {
            out.push_str(&format!(
                "  Suggested command (unverified; inspect and run from the selected root): {}\n",
                raw
            ));
        } else if finding.language == Some(LanguageId::Python) {
            out.push_str("  Verify: no verified command; select and run a project test from the selected root\n");
        } else {
            out.push_str(&format!(
                "  Verify command: {} ({})\n",
                placement.verify_command, placement.verify_confidence
            ));
        }
    }
    if finding.recommended_next_step.is_some() {
        // #4323: wrap, never truncate. The guidance leads with context and
        // ends with the imperative, so a hard cut deletes the remedy. Text
        // that fits the line budget keeps its single line.
        let next_step = without_packet_refusal(&reconcile_next_step(finding));
        let prefix = next_step_prefix(&next_step);
        // #7756: labelled field line — no trailing period on the value.
        let collapsed =
            trim_field_period(&next_step.split_whitespace().collect::<Vec<_>>().join(" "))
                .to_string();
        if prefix.chars().count() + collapsed.chars().count() <= LINE_BUDGET {
            out.push_str(&format!("{prefix}{collapsed}\n"));
        } else {
            out.push_str(&wrap_human_prose(&collapsed, prefix, "    "));
            out.push('\n');
        }
    }
    // The digest prints only the first two evidence lines, so either wording
    // renders the same text here; the check flag keeps the historical form.
    let evidence = evidence_path_lines(finding, JsonPointerWording::CheckFlag);
    if !evidence.is_empty() {
        // #4324: evidence ordering is pipeline-ordered (reach, infection,
        // propagation, observation, discriminator), so the positional 2-line
        // window below used to hide the decisive stages behind a bare count.
        // Print the five stage states compactly — every stage is always
        // named, because `evidence_path_lines` builds all five lines for
        // every finding — and keep only the per-stage prose detail inside
        // the window.
        out.push_str(&format!(
            "  Evidence: reach {} · infection {} · propagation {} · observation {} · assertion {}\n",
            finding.ripr.reach.state.as_str(),
            finding.ripr.infect.state.as_str(),
            finding.ripr.propagate.state.as_str(),
            finding.ripr.reveal.observe.state.as_str(),
            compact_discriminator_token(finding),
        ));
        // #9373 item 1 / #10481: the digest keeps one pointer line beside the
        // evidence, never the ten-line glossary between the finding and its
        // next step. The full block prints once after the top finding on a
        // first run (see `evidence_legend_block`), so first-run tracking in
        // `check` still records only a legend that actually rendered.
        // A run that prints that block (first run, or `--legend` itself)
        // skips the pointer: telling the reader to rerun with `--legend`
        // above the legend it already shows is a doubled, circular line.
        if evidence_legend_block(config).is_none() {
            out.push_str(
                "    Terms: rerun with `--legend` for the stage, state and summary definitions\n",
            );
        }
        // A stage detail that repeats the missing-evidence line above adds
        // no fact to the two-line window; the full form keeps it.
        let details: Vec<String> = evidence
            .iter()
            .map(|line| super::evidence_lines::plain_internal_wording(line))
            .filter(|line| {
                !digest_missing.as_ref().is_some_and(|(_, value)| {
                    line.split_once(": ")
                        .is_some_and(|(_, detail)| restates_digest_fact(detail, value))
                })
            })
            .collect();
        for line in details.iter().take(2) {
            // #7756: list-item values carry no trailing period.
            out.push_str(&format!("    - {}\n", trim_field_period(&one_line(line))));
        }
        if details.len() > 2 {
            out.push_str(&format!(
                "    - {} more detail line(s) in --format human-full\n",
                details.len() - 2
            ));
        }
    }
    out
}

/// Compact discriminator token for the #4324 stage-states line. The
/// `discriminate` stage grades the strongest related oracle, not whether that
/// oracle distinguishes the changed behavior, so for a non-`exposed` finding
/// a `yes` grade must not read as "a discriminator exists" — the digest may
/// simultaneously name the missing discriminator (an input or assertion).
/// Mirror the semantic
/// `discriminator_evidence_line` keeps for the full evidence line: only an
/// `exposed` finding (or a non-`yes` grade) prints the bare state.
fn compact_discriminator_token(finding: &Finding) -> &'static str {
    let stage = &finding.ripr.reveal.discriminate;
    if finding.class == ExposureClass::Exposed || stage.state != StageState::Yes {
        return stage.state.as_str();
    }
    if finding.activation.missing_discriminators.is_empty() {
        "not established"
    } else {
        "missing"
    }
}

/// A `weakly_exposed` finding whose only reach is proximity and whose
/// transitive or macro reach witness ripr could not trace (#7071): it names
/// a limit, so it claims no missing test.
pub(super) fn untraced_reach_weak_finding(finding: &Finding) -> bool {
    finding.class == ExposureClass::WeaklyExposed
        && finding.stop_reasons.iter().any(|reason| {
            matches!(
                reason,
                crate::domain::StopReason::TransitiveReachUnresolved
                    | crate::domain::StopReason::MacroReachUnresolved
            )
        })
}

/// A `no_static_path` finding whose producer found a test entry that may
/// reach the owner through a transitive or macro path it could not trace
/// (RIPR-SPEC-0114/0117/0118). The class keeps its fail-closed name, but the
/// plain words must not say no test reaches the change.
pub(super) fn untraced_reach_no_path_finding(finding: &Finding) -> bool {
    finding.class == ExposureClass::NoStaticPath
        && finding.stop_reasons.iter().any(|reason| {
            matches!(
                reason,
                crate::domain::StopReason::TransitiveReachUnresolved
                    | crate::domain::StopReason::MacroReachUnresolved
            )
        })
}

/// The `Why no path` reason for [`untraced_reach_no_path_finding`].
pub(super) const UNTRACED_REACH_NO_PATH_HINT: &str = "a test may reach this change through a call path ripr does not trace; this does not show that the tests miss it";

/// Collapse a possibly-multi-line value to one bounded display line.
///
/// This is the *digest* policy: the digest shows one selected finding and routes
/// the reader to `--format human-full`, so losing detail here is recoverable.
/// The full form must not use it — see [`wrapped_fragment`].
pub(super) fn one_line(value: &str) -> String {
    let collapsed = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= LINE_BUDGET {
        collapsed
    } else {
        let mut truncated = collapsed.chars().take(LINE_BUDGET).collect::<String>();
        // Cut at a word boundary when one is near, so the line never ends
        // mid-word ("places amo…"); a long unbroken token still cuts hard.
        if let Some(space) = truncated.rfind(" ")
            && truncated[space..].chars().count() <= WORD_BOUNDARY_SLACK
        {
            truncated.truncate(space);
        }
        // Never leave a code span open: "input `discountedTotal(…" reads as
        // a broken command. Cut before the unmatched backtick when that loses
        // little; when the span is long, keep its start and close it
        // ("`xxxx…`") instead of wiping the line down to "see…".
        if truncated.matches('`').count() % 2 == 1
            && let Some(open) = truncated.rfind('`')
        {
            if truncated[open..].chars().count() <= CODE_SPAN_SLACK {
                truncated.truncate(open);
                truncated.truncate(truncated.trim_end().len());
            } else {
                truncated.push_str("…`");
                return truncated;
            }
        }
        truncated.push('…');
        truncated
    }
}

/// Maximum displayed characters for one rendered source fragment.
const LINE_BUDGET: usize = 180;

/// How far back from [`LINE_BUDGET`] `one_line` looks for a word boundary.
const WORD_BOUNDARY_SLACK: usize = 30;

/// Longest open code span `one_line` drops whole rather than closing.
const CODE_SPAN_SLACK: usize = 60;

/// Render a changed-source fragment for the exhaustive surface: **complete**,
/// but hard-wrapped so no display line runs past the budget.
///
/// Truncating here would be wrong in two ways that review on #2752 caught:
///
/// - `--format json` serializes only `probe.expression`, never `probe.before`
///   or `probe.after` (`output/json/report.rs`). When a long `before` differs
///   from the shorter probe expression — the normal case for a widened branch —
///   truncating the full form would leave the complete changed source in *no*
///   ripr output at all.
/// - Collapsing whitespace can erase the delta itself. A diff that changes
///   `"a  b"` to `"a b"` renders as two identical lines once whitespace is
///   normalized, hiding exactly the behavior that changed.
///
/// Printable Unicode wraps by display cells without separating an extended
/// grapheme cluster. An indivisible cluster wider than the budget stays intact.
/// Every character survives, including runs of spaces. Tabs and control escape
/// expansion retain their existing policy; this is not a terminal-size bound.
fn wrapped_fragment(label: &str, value: &str) -> String {
    // The label column is the continuation indent, so wrapped lines line up
    // under the value rather than under the field name.
    let indent = " ".repeat(label.chars().count());
    let budget = LINE_BUDGET.saturating_sub(indent.chars().count()).max(1);
    // Wrap each source line on its own. Chunking the whole value would count
    // the embedded newlines toward the budget and cut a short line mid-token
    // (`BuildMetadata::EM` / `PTY,`) once a multi-line fragment's total length
    // passed the budget. A source line keeps its own leading whitespace and
    // starts at the left margin, as before; only a chunk split off an
    // over-budget line takes the continuation indent.
    let mut out = String::new();
    for (line_index, line) in value.split('\n').enumerate() {
        out.push_str(if line_index == 0 { label } else { "" });
        let mut cells: usize = 0;
        let mut has_grapheme = false;
        for grapheme in line.graphemes(true) {
            // Preserve ASCII chunking, including the historical one-character
            // cost for raw tabs/controls; terminal handling occurs afterward.
            let width = if grapheme.is_ascii() {
                grapheme.len()
            } else {
                grapheme.width()
            };
            if has_grapheme && cells.saturating_add(width) > budget {
                out.push('\n');
                out.push_str(&indent);
                cells = 0;
            }
            out.push_str(grapheme);
            cells = cells.saturating_add(width);
            has_grapheme = true;
        }
        out.push('\n');
    }
    out
}

/// Marks a match-arm `after:` row that carries only the arm head.
///
/// The probe keeps the parser's head shape (`Tier::Pro =>`) as `after` while the
/// paired `before` can be the whole old arm (`Tier::Pro => seats * 20 + 5,`).
/// Printed side by side, the head alone reads as an arm that lost its body. The
/// probe fields are consumed by arm-selection classification, so the human row
/// says what it shows and where to read the arm instead of changing them.
///
/// The note prints only when the head text is unchanged between `before` and
/// `after` (the edit is then to the body, which the probe does not carry). A
/// changed head may or may not have a changed body, and the producer joins the
/// old body into `before` for a multiline head, so those print no note. Arrows
/// are located on the comment/string-masked text, so `"a=>b" =>` and
/// `0 /* => */ =>` are one head. The location is the probe's head line, not a
/// body coordinate: the row says to open the arm there.
fn match_arm_head_only_note(
    finding: &Finding,
    before: Option<&str>,
    after: &str,
    root: &Path,
) -> Option<String> {
    if finding.probe.family != ProbeFamily::MatchArm {
        return None;
    }
    let after = after.trim();
    let masked_after = crate::analysis::mask_comments_and_strings(after);
    let arrow = masked_after.find("=>")?;
    // The mask locates code, but erases even a complete literal body. Keep
    // literal existence from the same lexer; comments/unread markers are empty.
    let has_body = |text: &str, masked: &str| {
        !masked.trim().is_empty()
            || !crate::analysis::rust_identity_spans(text)
                .literal_ranges
                .is_empty()
    };
    if has_body(&after[arrow + 2..], &masked_after[arrow + 2..]) {
        return None;
    }
    let before = before?.trim();
    let masked_before = crate::analysis::mask_comments_and_strings(before);
    let before_arrow = masked_before.find("=>")?;
    if !has_body(
        &before[before_arrow + 2..],
        &masked_before[before_arrow + 2..],
    ) {
        return None;
    }
    if before.get(..before_arrow)?.trim() != after.get(..arrow)?.trim() {
        return None;
    }
    Some(format!(
        "          (arm head only; open the arm at {}:{} to read its new body)\n",
        crate::output::path::human_location_text(root, &finding.probe.location.file),
        finding.probe.location.line
    ))
}

/// The note under a predicate's `after` row when `after` is only the new
/// condition but `before` is the whole old line (#15420).
///
/// The producer cuts `before` to the old condition only when the edit stays
/// inside it. When the block body changed too (`if total >= 100 { total - 10 }`
/// to `if total > 200 { total - 25 }`), `before` stays the whole old line,
/// because classifiers rebuild the old owner from it and a cut would hide the
/// body change. The bare condition then reads as if the block were deleted,
/// so the row says it is the condition and where the new line is. The block
/// is located on comment/string-masked text, so a `{` inside a literal is not
/// a block. Display only: `before` and `after` are printed unchanged.
fn condition_only_note(finding: &Finding, root: &Path) -> Option<String> {
    if !crate::analysis::before_is_whole_line_over_condition(finding) {
        return None;
    }
    Some(format!(
        "          (condition only; before is the whole old line; open {}:{} to read the new line)\n",
        crate::output::path::human_location_text(root, &finding.probe.location.file),
        finding.probe.location.line
    ))
}

pub(crate) fn render_finding_with_config(
    finding: &Finding,
    config: &RiprConfig,
    root: &Path,
    wording: JsonPointerWording,
) -> String {
    render_finding_with_shared_sections(
        finding,
        config,
        root,
        wording,
        None,
        None,
        FindingBlockStyle {
            plain_repair_card_wording: true,
            full_record_command: None,
        },
    )
}

/// Per-surface choices for one rendered finding block.
#[derive(Clone, Copy)]
pub(crate) struct FindingBlockStyle<'a> {
    /// Plain wording on the Python repair card (explain and single-finding
    /// renders) instead of check's listing wording.
    pub(crate) plain_repair_card_wording: bool,
    /// `explain` (#18348): the scoped `ripr check ... --format human-full`
    /// command that prints the preview actionability record the explain
    /// block trims. `None` renders that record in full.
    pub(crate) full_record_command: Option<&'a str>,
}

/// #15325: the TypeScript preview adapter also analyzes JavaScript, and its
/// producers phrase evidence and advice as "TypeScript preview ...". A
/// finding whose own language is JavaScript names JavaScript in the human
/// block; TypeScript findings and every other language keep their text. JSON
/// and agent contracts keep the producer strings byte-identical, because the
/// adapter identity is part of those contracts (consumers match prefixes
/// such as `TypeScript preview advisory:`).
///
/// Only an adapter-phrase `TypeScript` is renamed: a whole word, not part of
/// `TypeScript/JavaScript` or `Bun/TypeScript`, whose next word or previous
/// word is one of the adapter's own phrase words. Whitespace between the two
/// words may include a wrap break, because this runs on the wrapped block;
/// both names have the same length, so the wrap layout is unchanged.
///
/// Text the analyzed project wrote is never renamed: a backtick-quoted span,
/// and every occurrence of the finding's own source values (changed
/// expressions, owner, file, related test names, files and oracles, flow
/// sinks and sink texts) that contain `TypeScript`. A source value that the
/// renderer wraps across lines is protected per line only where a whole
/// value line appears; that residual is limited to values over a line long.
pub(super) fn name_finding_language(finding: &Finding, rendered: String) -> String {
    if finding.language != Some(LanguageId::JavaScript) || !rendered.contains("TypeScript") {
        return rendered;
    }
    const NAME: &str = "TypeScript";
    const NEXT_WORDS: [&str; 6] = [
        "preview",
        "repair",
        "evidence",
        "test",
        "discriminator",
        "discriminators",
    ];
    const PREVIOUS_WORDS: [&str; 6] = [
        "changed",
        "complete-contract",
        "heuristic",
        "related",
        "external",
        "bounded",
    ];
    let protected = project_text_ranges(finding, &rendered, NAME);
    let word_char = |c: char| c.is_alphanumeric() || c == '/' || c == '_';
    let mut named = String::with_capacity(rendered.len());
    let mut rest = rendered.as_str();
    while let Some(at) = rest.find(NAME) {
        let absolute = rendered.len() - rest.len() + at;
        let (before, from) = rest.split_at(at);
        let after = &from[NAME.len()..];
        named.push_str(before);
        let previous_text = named.trim_end();
        let whole_word = !named.ends_with(word_char) && !after.starts_with(word_char);
        let next_word = after
            .trim_start()
            .split(|c: char| !(c.is_alphanumeric() || c == '-'))
            .next()
            .unwrap_or("");
        let previous_word = previous_text
            .rsplit(|c: char| !(c.is_alphanumeric() || c == '-'))
            .next()
            .unwrap_or("");
        let separated = after.starts_with(char::is_whitespace);
        let previous_separated = named.ends_with(char::is_whitespace);
        let adapter_phrase = (separated && NEXT_WORDS.contains(&next_word))
            || (previous_separated && PREVIOUS_WORDS.contains(&previous_word));
        let project_text = protected.iter().any(|range| range.contains(&absolute));
        named.push_str(if whole_word && adapter_phrase && !project_text {
            "JavaScript"
        } else {
            NAME
        });
        rest = after;
    }
    named.push_str(rest);
    named
}

/// Byte ranges of `rendered` that quote the analyzed project's own text and
/// contain `name`: backtick spans on one line, and occurrences of the
/// finding's source values (#15325).
fn project_text_ranges(
    finding: &Finding,
    rendered: &str,
    name: &str,
) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    for line_start in std::iter::once(0).chain(rendered.match_indices('\n').map(|(at, _)| at + 1)) {
        let line = rendered[line_start..].split('\n').next().unwrap_or("");
        let mut ticks = line.match_indices('`').map(|(at, _)| at);
        while let (Some(open), Some(close)) = (ticks.next(), ticks.next()) {
            if line[open..close].contains(name) {
                ranges.push(line_start + open..line_start + close + 1);
            }
        }
    }
    let probe = &finding.probe;
    let mut values: Vec<String> = vec![
        probe.expression.clone(),
        probe.location.file.display().to_string(),
    ];
    values.extend(probe.before.iter().cloned());
    values.extend(probe.after.iter().cloned());
    values.extend(probe.owner.iter().map(|owner| owner.0.clone()));
    for test in &finding.related_tests {
        values.push(test.name.clone());
        values.push(test.file.display().to_string());
        values.extend(test.oracle.iter().cloned());
    }
    values.extend(finding.flow_sinks.iter().map(|sink| sink.text.clone()));
    values.extend(finding.changed_sink.iter().cloned());
    values.extend(finding.observed_sink.iter().cloned());
    for value in values.iter().filter(|value| value.contains(name)) {
        for piece in std::iter::once(value.as_str()).chain(value.lines()) {
            let piece = piece.trim();
            if piece.contains(name) {
                ranges.extend(
                    rendered
                        .match_indices(piece)
                        .map(|(at, matched)| at..at + matched.len()),
                );
            }
        }
    }
    ranges
}

pub(super) fn render_finding_with_shared_sections(
    finding: &Finding,
    config: &RiprConfig,
    root: &Path,
    wording: JsonPointerWording,
    shared: Option<&super::shared::SharedSections>,
    files: Option<&[Option<&Path>]>,
    style: FindingBlockStyle<'_>,
) -> String {
    name_finding_language(
        finding,
        render_finding_block(finding, config, root, wording, shared, files, style),
    )
}

fn render_finding_block(
    finding: &Finding,
    config: &RiprConfig,
    root: &Path,
    wording: JsonPointerWording,
    shared: Option<&super::shared::SharedSections>,
    files: Option<&[Option<&Path>]>,
    style: FindingBlockStyle<'_>,
) -> String {
    let FindingBlockStyle {
        plain_repair_card_wording,
        full_record_command,
    } = style;
    let mut out = String::new();
    let severity = display_severity(finding, config);
    out.push_str(&format!(
        "{} {}:{}\n",
        severity.to_ascii_uppercase(),
        // The shared finding-location owner (#5996): the header line an
        // agent joins against check JSON, MCP items and LSP packets.
        crate::output::path::prose_path_text(&crate::analysis::finding_location_text(
            root,
            &finding.probe.location.file
        )),
        finding.probe.location.line
    ));
    // #4321: name the finding this block carries, so a reader routed here by
    // the digest's `--format human-full` pointer can run `ripr explain` /
    // `ripr context` and cross-reference the JSON `id` without counting
    // identical-looking headers.
    out.push_str(&format!("  id: {}\n", finding.id));

    // #2752: these three printed at full source width, so a long changed
    // expression (a chained iterator, a jq pipeline, a heredoc) rendered 400+
    // characters on one line inside output whose every other line stays under
    // ~100. They are bounded by wrapping rather than truncation, because this is
    // the only surface that carries `before`/`after` at all — see
    // `wrapped_fragment`.
    out.push_str("\nChanged\n");
    let before_text = finding.probe.before.as_deref();
    if let Some(before) = &finding.probe.before {
        out.push_str(&wrapped_fragment("  before: ", before));
        // #15420: the old condition at the granularity of `after`, when the
        // whole old line has one readable `if`/`while` head.
        if let Some(condition) = crate::analysis::old_condition_of_whole_line(finding) {
            out.push_str(&wrapped_fragment("          old condition: ", &condition));
        }
    }
    if let Some(after) = &finding.probe.after {
        out.push_str(&wrapped_fragment("  after:  ", after));
        if let Some(note) = match_arm_head_only_note(finding, before_text, after, root) {
            out.push_str(&note);
        }
        if let Some(note) = condition_only_note(finding, root) {
            out.push_str(&note);
        }
    } else {
        out.push_str(&wrapped_fragment("  expr:   ", &finding.probe.expression));
    }
    // Revision labelling (#3281): base-side evidence stays visible here —
    // the human surface explicitly supports historical context — but is
    // labelled non-actionable so it cannot read as a current obligation.
    if let Some(disclosure) = finding.source_currentness_disclosure() {
        out.push_str(&format!("  source:  {disclosure}\n"));
    }

    // #10691: lead with the plain change type; the stable family/delta tokens
    // follow, glossed, so they still grep against JSON and docs.
    out.push_str("\nChange type\n");
    out.push_str(&format!(
        "  {}\n  family: {}\n  delta:  {} ({})\n",
        plain_change_type(&finding.probe.family),
        finding.probe.family.as_str(),
        finding.probe.delta.as_str(),
        plain_delta(&finding.probe.delta),
    ));
    if let Some(owner) = &finding.probe.owner {
        // An owner symbol can carry its file's name.
        out.push_str(&format!(
            "  owner:  {}\n",
            crate::output::path::prose_path_text(&owner.0)
        ));
    }
    // #17796: the shared accessor, so a TypeScript preview gap id that check
    // JSON, SARIF and GitHub name is printed here too.
    if let Some(gap_id) =
        crate::output::typescript_packet_projection::finding_canonical_gap_id(finding)
    {
        out.push_str(&format!(
            "  gap id (for scripts): {}\n",
            crate::output::human::cap_rendered_identity(&gap_id)
        ));
    }

    if should_render_language_metadata(finding) {
        out.push_str("\nLanguage\n");
        if let Some(language) = finding.language {
            out.push_str(&format!("  language: {}\n", language.as_str()));
        }
        if let Some(status) = finding.language_status {
            out.push_str(&format!("  status: {}\n", status.as_str()));
        }
        if let Some(owner_kind) = finding.owner_kind {
            out.push_str(&format!("  owner kind: {}\n", owner_kind.as_str()));
        }
    }

    if let Some(actionability) = preview_actionability_for(finding) {
        // #18348 trims the blocked record for TypeScript/JavaScript, the
        // languages its spec note covers; other preview languages keep it.
        // The trimmed block points at the explain run's own scoped check.
        let trimmed_full_record = full_record_command.filter(|_| {
            wording == JsonPointerWording::ExplainNamesCheck
                && matches!(
                    finding.language,
                    Some(LanguageId::TypeScript | LanguageId::JavaScript)
                )
        });
        push_preview_actionability(&mut out, &actionability, trimmed_full_record);
    }

    out.push_str("\nStatic exposure\n");
    out.push_str(&format!(
        "  {} ({}, confidence {:.2})\n",
        finding.class.as_str(),
        severity,
        finding.confidence
    ));
    // `ripr explain` is where a reader asks "why this verdict"; give the
    // plain-language reason the check digest gives, in the same words, next
    // to the internal token instead of leaving the token unexplained.
    // `--format human-full` keeps its integrator-facing block unchanged.
    if wording == JsonPointerWording::ExplainNamesCheck
        && let Some(line) = why_class_line(finding)
    {
        out.push_str(&format!("  {line}\n"));
    }
    if let Some(line) = crate::domain::why_capped_line(&finding.confidence_basis, finding.language)
    {
        out.push_str(&format!("  {line}\n"));
    }

    out.push_str("\nEvidence\n");
    if let Some(shared) = shared {
        out.push_str(&shared.evidence);
    } else {
        for line in super::evidence_lines::evidence_path_lines_with_files(finding, wording, files) {
            push_evidence_line(&mut out, &line);
        }
    }

    let weakness = weakness_lines(finding);
    if !weakness.is_empty() {
        out.push_str("\nWeakness\n");
        for line in weakness {
            // #7756: list-item values carry no trailing period.
            out.push_str(&format!("  - {}\n", trim_field_period(&line)));
        }
    }

    let partial_search = crate::output::next_step::partial_reach_search(finding);
    let stop_reasons = finding.effective_stop_reasons();
    if !stop_reasons.is_empty() {
        out.push_str("\nStop reasons:\n");
        for reason in &stop_reasons {
            // #10691: the sentence leads, the stable token follows.
            out.push_str(&format!(
                "  - {} ({})\n",
                reason.describe(),
                reason.as_str()
            ));
            // A proc-macro abstention can accompany a stopped search.
            // Preserve its own guidance instead of prescribing a test.
            if *reason == crate::domain::StopReason::StaticProbeUnknown && partial_search {
                continue;
            }
            // A gap-evidence stop always rides a named static limitation, whose
            // `Next:` line is specific; the generic stop-reason line would
            // compete with it.
            if *reason == crate::domain::StopReason::GapEvidenceUnresolved
                && finding.static_limit_kind.is_some()
            {
                continue;
            }
            // #18905: a reach-family static limitation's `Next:` names the
            // route-specific recovery (call the returned closure, go through
            // the public API, ...). The generic reach line above it would
            // contradict it, for example by saying to call a nested function
            // a test cannot name.
            if *reason == crate::domain::StopReason::TransitiveReachUnresolved
                && finding
                    .static_limit_kind
                    .as_ref()
                    .is_some_and(is_reach_limitation)
            {
                continue;
            }
            out.push_str(&format!("    Next: {}\n", reason.next_step()));
        }
    }

    // #1162 explain enhancement: when a named static limitation is present,
    // surface its plain-English meaning (not just the snake_case token) so a CLI
    // reader understands *why* ripr could not resolve the path. Fail-closed
    // disclosure only — `describe()` asserts no coverage.
    if let Some(static_limit_kind) = &finding.static_limit_kind {
        let (description, next) = crate::domain::python_static_limit_guidance(&finding.missing)
            .map(|(cause, next)| (std::borrow::Cow::Borrowed(cause), next))
            .unwrap_or_else(|| {
                (
                    static_limit_kind.describe_for_family(&finding.probe.family),
                    static_limit_kind.next_step_for_language(finding.language),
                )
            });
        // An incomplete search has its own explanation and rerun advice.
        // The default helper-path remedy would prescribe a test here.
        let description = match finding.missing.first() {
            Some(cause) if partial_search => std::borrow::Cow::Borrowed(cause.as_str()),
            _ => description,
        };
        out.push_str("\nStatic limitation\n");
        out.push_str(&format!(
            "  {} \u{2014} {}\n",
            static_limit_kind.as_str(),
            description
        ));
        if !partial_search {
            out.push_str(&format!("  Next: {next}\n"));
        }
    }

    // RIPR-SPEC-0115/0117: when a Rust reach limitation (on a no_static_path
    // finding, or a proximity-only weakly_exposed one, #7071) named a
    // witnessing test, surface it in human output as a concrete "Where to look"
    // pointer. The witness prose lives in `evidence` (the limitation channel);
    // we recognize it by the shared prefix so JSON evidence and human output
    // stay single-sourced.
    if let Some(witness) = finding
        .evidence
        .iter()
        .find(|line| line.starts_with(crate::domain::TRANSITIVE_REACH_WITNESS_PREFIX))
    {
        out.push_str("\nWhere to look\n");
        out.push_str(&format!("  {witness}\n"));
    }

    let limitation_details = limitation_detail_lines(finding);
    if !limitation_details.is_empty() {
        out.push_str("\nLimitation detail\n");
        for (label, value) in limitation_details {
            out.push_str(&format!("  {label}: {value}\n"));
        }
    }

    // #11926: the one recommended action leads the Python repair card, whose
    // stop conditions and limits are about 20 lines of reference detail. Every
    // other branch keeps the historical order (card, then Next step).
    let push_next_step = |out: &mut String| {
        if finding.recommended_next_step.is_some() {
            out.push_str("\nNext step\n");
            if let Some(guidance) = shared.and_then(|shared| shared.guidance.as_deref()) {
                out.push_str(guidance);
            } else {
                // #7756: labelled field line — no trailing period on the value.
                out.push_str(&format!(
                    "  {}\n",
                    trim_field_period(&reconcile_next_step(finding))
                ));
            }
        }
    };
    let mut next_step_pushed = false;
    if let Some(card) = python_repair_card(finding) {
        push_next_step(&mut out);
        next_step_pushed = true;
        push_python_repair_card(&mut out, &card, finding, root, plain_repair_card_wording);
    } else if let Some(card) = typescript_preview_card(finding) {
        let explain = wording == JsonPointerWording::ExplainNamesCheck;
        push_typescript_preview_card(&mut out, &card, finding, root, explain);
        // §PR8 (RIPR-SPEC-0088): surface the full work-packet field-note when
        // actionable, or the named limitation when blocked. Emitted after the
        // preview card so it reads as a separate operator-facing section.
        push_typescript_repair_packet_field_note(&mut out, finding, root, explain);
    } else if let Some((card, _)) = perl_preview_projection_for(finding) {
        push_shared_preview_card(&mut out, &card);
    } else if let Some(placement) = finding
        .is_candidate_actionable()
        .then(|| repair_placement_from_evidence(finding))
        .flatten()
    {
        // Base-side evidence names no candidate edit target (#3281), so it
        // gets no repair placement, as JSON omits one.
        out.push_str("\nRepair placement\n");
        out.push_str(&format!("  suggested file: {}\n", placement.test_file));
        out.push_str(&format!(
            "  {}: {}\n",
            suggested_test_label(finding),
            placement.test_name
        ));
        if let Some(node_id) = placement.test_node_id {
            out.push_str(&format!("  pytest node: {node_id}\n"));
        }
        if finding.language == Some(LanguageId::Python) {
            push_project_pytest_forms(&mut out, finding, root);
            if let Some(action) = rooted_pytest_action(finding, root) {
                out.push_str(&format!("  verify (Bash): {action}\n"));
                out.push_str(&format!(
                    "  verify confidence: {}\n",
                    placement.verify_confidence
                ));
            } else if let Some(raw) = manual_python_raw(finding) {
                out.push_str(&format!("  suggested command (unverified; inspect and run from the selected root): {raw}\n"));
            } else {
                out.push_str("  verify: no verified command; select and run a project test from the selected root\n");
            }
        } else {
            out.push_str(&format!(
                "  verify: {} ({})\n",
                placement.verify_command, placement.verify_confidence
            ));
        }
    }

    if !next_step_pushed {
        push_next_step(&mut out);
    }

    if shared.is_some() {
        // The catalogue owns section spacing for this compact exhaustive CLI
        // form. Raw multiline literals have already refused sharing; removing
        // empty separator lines here cannot remove a source/evidence line.
        out.split_inclusive('\n')
            .filter(|line| *line != "\n")
            .collect()
    } else {
        out
    }
}

pub(super) fn push_evidence_line(out: &mut String, line: &str) {
    // #7756: list-item values carry no trailing period, matching the sibling
    // stage lines; free-standing prose keeps its sentence period.
    let plain = super::evidence_lines::plain_internal_wording(line);
    let line = trim_field_period(&plain);
    if is_wrappable_advisory_prose(line) {
        out.push_str(&wrap_human_prose(line, "  - ", "    "));
    } else {
        out.push_str(&format!("  - {line}"));
    }
    out.push('\n');
}

fn limitation_detail_lines(finding: &Finding) -> Vec<(&'static str, &str)> {
    [
        (
            "last established edge",
            crate::domain::LIMITATION_LAST_ESTABLISHED_EDGE_PREFIX,
        ),
        (
            "first unresolved edge",
            crate::domain::LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX,
        ),
        (
            "analyzer route",
            crate::domain::LIMITATION_ANALYZER_ROUTE_PREFIX,
        ),
        ("non-claim", crate::domain::LIMITATION_NON_CLAIM_PREFIX),
    ]
    .into_iter()
    .filter_map(|(label, prefix)| {
        finding
            .evidence
            .iter()
            .find_map(|line| line.trim().strip_prefix(prefix).map(str::trim))
            .map(|value| (label, value))
    })
    .collect()
}

/// `explain` (#18348) is the user's drill-in: for a blocked packet it keeps
/// that the packet is not ready and why, and leaves the producer's internal record
/// (authority token, gap state, category, missing field names, the analyzer's
/// own next capability, raw evidence refs) to `--format human-full` and JSON.
/// `trimmed_full_record` is the scoped `ripr check ... --format human-full`
/// command that prints that record; `None` renders the record in full.
fn push_preview_actionability(
    out: &mut String,
    actionability: &PreviewActionability,
    trimmed_full_record: Option<&str>,
) {
    out.push_str("\nPreview actionability\n");
    if let Some(full_record_command) = trimmed_full_record
        && !actionability.repair_packet_ready
    {
        out.push_str("  repair packet ready: false\n");
        out.push_str(&format!(
            "  why not actionable: {}\n",
            actionability.why_not_actionable
        ));
        if let Some(unlock_condition) = &actionability.unlock_condition {
            out.push_str(&format!("  unlock condition: {unlock_condition}\n"));
        }
        out.push_str(&format!("  full record: {full_record_command}\n"));
        return;
    }
    out.push_str(&format!(
        "  authority: {}\n",
        actionability.authority_boundary
    ));
    out.push_str(&format!("  gap state: {}\n", actionability.gap_state));
    out.push_str(&format!(
        "  category: {}\n",
        actionability.actionability_category
    ));
    out.push_str(&format!(
        "  repair packet ready: {}\n",
        actionability.repair_packet_ready
    ));
    // RIPR-SPEC-0088 §PR8: an actionable finding must not emit
    // "why not actionable" / "evidence needed" / blocked-case messaging — that
    // contradicts the complete packet. Relabel to "why actionable" and the
    // actual repair action, and drop the "evidence needed" line.
    if actionability.repair_packet_ready {
        out.push_str(&format!(
            "  why actionable: {}\n",
            actionability.why_not_actionable
        ));
        out.push_str(&format!(
            "  repair action: {}\n",
            actionability.repair_route
        ));
    } else {
        out.push_str(&format!(
            "  why not actionable: {}\n",
            actionability.why_not_actionable
        ));
        out.push_str(&format!("  repair route: {}\n", actionability.repair_route));
    }
    if !actionability.missing_actionability_fields.is_empty() {
        out.push_str(&format!(
            "  missing fields: {}\n",
            actionability.missing_actionability_fields.join(", ")
        ));
    }
    if !actionability.missing_graph_legs.is_empty() {
        out.push_str(&format!(
            "  missing graph legs: {}\n",
            actionability.missing_graph_legs.join(", ")
        ));
    }
    if let Some(unlock_condition) = &actionability.unlock_condition {
        out.push_str(&format!("  unlock condition: {unlock_condition}\n"));
    }
    if !actionability.repair_packet_ready && !actionability.evidence_needed_to_promote.is_empty() {
        out.push_str(&format!(
            "  evidence needed: {}\n",
            actionability.evidence_needed_to_promote
        ));
    }
    for raw_ref in &actionability.raw_evidence_refs {
        out.push_str("  raw evidence: ");
        push_raw_ref(out, raw_ref);
        out.push('\n');
    }
}

fn push_raw_ref(out: &mut String, raw_ref: &PreviewRawEvidenceRef) {
    if let (Some(file), Some(line)) = (raw_ref.file.as_deref(), raw_ref.line) {
        if let Some(leg) = &raw_ref.leg {
            out.push_str(&format!("{leg} "));
        }
        let file = crate::output::path::prose_path_text(file);
        out.push_str(&format!("{file}:{line}"));
        if let Some(kind) = &raw_ref.kind {
            out.push_str(&format!(" ({kind})"));
        }
        if let Some(source_id) = &raw_ref.source_id {
            out.push_str(&format!(" source={source_id}"));
        }
        if let Some(owner) = &raw_ref.owner {
            out.push_str(&format!(" owner={owner}"));
        }
        if let Some(sample) = &raw_ref.sample {
            out.push_str(&format!(" sample={sample}"));
        }
    } else {
        out.push_str(&raw_ref.raw);
    }
}

fn push_project_pytest_forms(out: &mut String, finding: &Finding, root: &Path) {
    let Some(forms) = crate::output::python_repair_card::ProjectPytestRoute::from_finding(finding)
        .and_then(|route| route.bound(root))
    else {
        return;
    };
    for (key, shell) in [("powershell", "PowerShell"), ("bash", "Git Bash")] {
        if let Some(command) = forms["shells"][key].as_str() {
            out.push_str(&format!("  verify from project ({shell}): {command}\n"));
        }
    }
}

fn push_python_repair_card(
    out: &mut String,
    card: &PythonRepairCard,
    finding: &Finding,
    root: &Path,
    plain_wording: bool,
) {
    let one_line = |text: &str| card.line_break_names.spell_in(text);
    out.push_str("\nPython repair card (preview/advisory)\n");
    out.push_str(&format!("  card version: {}\n", card.card_version));
    out.push_str(&format!("  canonical gap: {}\n", card.canonical_gap_id));
    out.push_str(&format!(
        "  authority: {} ({}/{})\n",
        card.authority_boundary, card.language, card.language_status
    ));
    out.push_str(&format!("  repair action: {}\n", card.repair_action));
    out.push_str(&format!("  changed owner: {}\n", card.changed_owner));
    out.push_str(&format!(
        "  changed behavior: {}\n",
        one_line(&card.changed_behavior)
    ));
    out.push_str(&format!(
        "  current test evidence: {}\n",
        one_line(&card.current_test_evidence)
    ));
    out.push_str(&format!(
        "  {}: {}\n",
        if plain_wording {
            "missing check"
        } else {
            crate::output::gap_vocabulary::MISSING_DISCRIMINATOR_LABEL
        },
        card.missing_discriminator
    ));
    out.push_str(&format!(
        "  recommended test shape: {}\n",
        one_line(&card.recommended_test_shape)
    ));
    out.push_str(&format!(
        "  suggested assertion: {}\n",
        card.suggested_assertion
    ));
    out.push_str(&format!(
        "  suggested file: {}\n",
        one_line(&card.suggested_test_file)
    ));
    out.push_str(&format!(
        "  {}: {}\n",
        suggested_test_label(finding),
        card.suggested_test_name
    ));
    if let Some(node_id) = &card.suggested_test_node_id {
        out.push_str(&format!("  pytest node: {}\n", one_line(node_id)));
    }
    push_project_pytest_forms(out, finding, root);
    if let Some(action) = rooted_pytest_action(finding, root) {
        out.push_str(&format!("  verify (Bash): {action}\n"));
        out.push_str(&format!(
            "  verify confidence: {}\n",
            card.verify_command_confidence
        ));
    } else if let Some(raw) = manual_python_raw(finding) {
        out.push_str(&format!(
            "  suggested command (unverified; inspect and run from the selected root): {}\n",
            raw
        ));
    } else {
        out.push_str(&format!("  verify: {NO_VERIFIED_COMMAND}\n"));
    }
    if let Some(command) = &card.receipt_command {
        out.push_str(&format!("  receipt command: {command}\n"));
    } else {
        out.push_str(&format!("  receipt: {}\n", card.receipt_status));
    }
    out.push_str(&format!("  receipt guidance: {}\n", card.receipt_guidance));
    out.push_str("  stop conditions:\n");
    for condition in &card.stop_conditions {
        let line = if plain_wording {
            super::evidence_lines::plain_stop_condition(condition)
        } else {
            condition.clone()
        };
        out.push_str(&format!("    - {line}\n"));
    }
    out.push_str("  limits:\n");
    for limit in &card.limits {
        out.push_str(&format!("    - {limit}\n"));
    }
}

fn push_typescript_preview_card(
    out: &mut String,
    card: &TypeScriptPreviewCard,
    finding: &Finding,
    root: &Path,
    explain: bool,
) {
    let names = crate::output::path::LineBreakNames::of_findings(root, [finding]);
    out.push_str("\nTypeScript preview card (advisory)\n");
    out.push_str(&format!("  card version: {}\n", card.card_version));
    out.push_str(&format!(
        "  authority: {} ({}/{})\n",
        card.authority_boundary, card.language, card.language_status
    ));
    out.push_str(&format!(
        "  owner: {}\n",
        crate::output::path::prose_path_text(&card.owner)
    ));
    if let Some(owner_kind) = &card.owner_kind {
        out.push_str(&format!("  owner kind: {owner_kind}\n"));
    }
    out.push_str(&format!(
        "  changed behavior: {}\n",
        names.spell_in(&card.changed_behavior)
    ));
    if let Some(test) = &card.related_test {
        out.push_str(&format!(
            "  related test: {}:{} {}\n",
            crate::output::path::prose_path_text(&test.file),
            test.line,
            crate::output::path::prose_path_text(&test.name)
        ));
    }
    out.push_str(&format!(
        "  oracle: {} ({})\n",
        card.oracle_kind, card.oracle_strength
    ));
    for (index, grip) in card.bun_cross_language_grips.iter().enumerate() {
        if card.bun_cross_language_grips.len() == 1 {
            out.push_str("  Bun cross-language grip:\n");
        } else {
            out.push_str(&format!(
                "  Bun cross-language grip {}/{}:\n",
                index + 1,
                card.bun_cross_language_grips.len()
            ));
        }
        out.push_str(&format!("    state: {}\n", grip.state));
        out.push_str(&format!(
            "    Rust seam: {} owner={} boundary={}\n",
            grip.rust_file, grip.rust_owner, grip.rust_boundary
        ));
        out.push_str(&format!(
            "    TypeScript evidence: {} verdict={} confidence={}\n",
            grip.ts_test_file, grip.ts_verdict, grip.bridge_confidence
        ));
        if !grip.missing_discriminators.is_empty() {
            out.push_str(&format!(
                "    missing discriminators: {}\n",
                grip.missing_discriminators.join(", ")
            ));
        }
        if !grip.missing_graph_legs.is_empty() {
            out.push_str(&format!(
                "    missing graph legs: {}\n",
                grip.missing_graph_legs.join(", ")
            ));
        }
        if let Some(unlock_condition) = &grip.unlock_condition {
            out.push_str(&format!("    unlock condition: {unlock_condition}\n"));
        }
        out.push_str(&format!(
            "    limitation category: {}\n",
            grip.limitation_category
        ));
        out.push_str(&format!("    repair route: {}\n", grip.repair_route));
        out.push_str(&format!("    action: {}\n", grip.action));
        out.push_str(&format!(
            "    suggested test file: {}\n",
            grip.suggested_test_file
        ));
        if let Some(placement) = &grip.placement {
            out.push_str(&format!(
                "    placement: rank {} {}\n",
                placement.rank, placement.suggested_test_file
            ));
            out.push_str(&format!("    placement reason: {}\n", placement.reason));
        }
        let proof_mode = stable_byte_proof_mode(grip);
        out.push_str(&format!("    proof mode: {}\n", proof_mode.mode));
        out.push_str(&format!("    proof mode reason: {}\n", proof_mode.reason));
        out.push_str(&format!(
            "    proof execution: runtime={} mutation={} miri={} proof_claim={}\n",
            proof_mode.runtime_execution,
            proof_mode.mutation_execution,
            proof_mode.miri_execution,
            proof_mode.proof_claim
        ));
        let advisory_packet = bun_cross_language_advisory_packet(grip);
        out.push_str("    advisory packet:\n");
        out.push_str(&format!(
            "      version: {}\n",
            advisory_packet.packet_version
        ));
        out.push_str(&format!(
            "      next action: {}\n",
            advisory_packet.next_action
        ));
        out.push_str(&format!(
            "      ts test file: {}\n",
            advisory_packet
                .ts_test_file
                .as_deref()
                .unwrap_or("not_applicable")
        ));
        out.push_str(&format!(
            "      suggested shape: {}\n",
            advisory_packet.suggested_shape
        ));
        out.push_str(&format!(
            "      stop condition: {}\n",
            advisory_packet.stop_condition
        ));
        out.push_str(&format!(
            "      must not change: {}\n",
            advisory_packet.must_not_change.join(", ")
        ));
        out.push_str(&format!(
            "      public repair packet: {}\n",
            advisory_packet.public_repair_packet
        ));
        out.push_str(&format!(
            "      repair packet ready: {}\n",
            advisory_packet.repair_packet_ready
        ));
        out.push_str(&format!("    authority: {}\n", grip.authority_boundary));
        out.push_str(&format!(
            "    repair packet ready: {}\n",
            grip.repair_packet_ready
        ));
    }
    if let Some(discriminator) = &card.missing_discriminator {
        out.push_str(&format!("  missing discriminator: {discriminator}\n"));
    }
    out.push_str(&format!(
        "  suggested assertion shape: {}\n",
        card.suggested_assertion_shape
    ));
    if !card.static_limits.is_empty() {
        out.push_str(&format!(
            "  static limits: {}\n",
            card.static_limits.join(", ")
        ));
    }
    if let Some(command) = &card.verify_command {
        let verify = one_line_command(crate::output::python_repair_card::human_verify_display(
            root,
            card.verify_cwd.as_deref(),
            command,
        ));
        out.push_str(&format!(
            "  verify: {}\n",
            verify.as_deref().unwrap_or(NO_VERIFIED_COMMAND)
        ));
    }
    // #18348: in `explain`, the Preview actionability block above already
    // says a blocked packet is not ready and why; repeating it here (with the
    // analyzer's own repair route) only restated internal state.
    if explain && !card.repair_packet_ready {
        push_card_limits(out, card);
        return;
    }
    out.push_str(&format!(
        "  repair packet ready: {}\n",
        card.repair_packet_ready
    ));
    // RIPR-SPEC-0088 §PR8: relabel for the actionable case so the card does not
    // emit blocked-case "why not actionable" / "only after available" text that
    // contradicts the complete packet.
    if card.repair_packet_ready {
        out.push_str(&format!("  why actionable: {}\n", card.why_not_actionable));
        out.push_str(&format!("  repair action: {}\n", card.repair_route));
    } else {
        out.push_str(&format!(
            "  why not actionable: {}\n",
            card.why_not_actionable
        ));
        out.push_str(&format!("  repair route: {}\n", card.repair_route));
    }
    push_card_limits(out, card);
}

fn push_card_limits(out: &mut String, card: &TypeScriptPreviewCard) {
    out.push_str("  limits:\n");
    for limit in &card.limits {
        out.push_str(&format!("    - {limit}\n"));
    }
}

/// Render the TypeScript repair packet field-note when actionable, or a named
/// limitation when blocked. Called from `render_finding_with_config` after the
/// preview card when the finding is TypeScript/JavaScript preview.
///
/// RIPR-SPEC-0088 §PR8: the full work-packet is surfaced ONLY when
/// `repair_packet_ready: true`; blocked findings get the named limitation.
///
/// `explain` (#18348) skips the blocked note unless it carries a target shape:
/// its limitation repeats the Preview actionability block, and its "next
/// capability needed" names analyzer work, not a step the user can take.
pub(crate) fn push_typescript_repair_packet_field_note(
    out: &mut String,
    finding: &Finding,
    root: &Path,
    explain: bool,
) {
    // Only emit for TypeScript/JavaScript preview findings.
    if !matches!(
        finding.language,
        Some(LanguageId::TypeScript | LanguageId::JavaScript)
    ) || !finding.is_candidate_actionable()
    {
        return;
    }

    let maybe_record = typescript_gap_record_for(finding);

    // The packet field-note is actionable only when the projected record
    // passes the SHARED validator — the same flip authority as the JSON
    // packet and `preview_actionability` (#4105). A projected-but-ineligible
    // record (e.g. the observed oracle input cannot reach the named
    // discriminator boundary) must not render as a delegatable packet.
    let record_is_actionable = maybe_record
        .as_ref()
        .is_some_and(|record| validate_agent_gap_record_packet(record).is_ok());

    match maybe_record {
        Some(record) if record_is_actionable => {
            // Actionable — render the full work-packet field-note.
            out.push_str("\nTypeScript repair packet (advisory)\n");
            out.push_str(&format!("  canonical gap: {}\n", record.canonical_gap_id));
            // Source / owner from anchor
            if let Some(anchor) = &record.anchor {
                let file = anchor.file.as_deref().unwrap_or("unknown");
                let line = anchor
                    .line
                    .map(|l| l.to_string())
                    .unwrap_or_else(|| "?".to_string());
                let owner = anchor.owner.as_deref().unwrap_or("unknown");
                out.push_str(&format!(
                    "  source: {} at {}:{line}\n",
                    crate::output::path::prose_path_text(owner),
                    crate::output::path::prose_path_text(file)
                ));
            }
            // Related test + oracle from repair_route
            if let Some(route) = &record.repair_route {
                if let Some(related) = &route.related_test {
                    out.push_str(&format!(
                        "  related test: {}\n",
                        crate::output::path::prose_path_text(related)
                    ));
                }
                if let Some(shape) = &route.assertion_shape {
                    out.push_str(&format!("  oracle: {shape}\n"));
                }
                // Allowed edit surface via shared fn
                let edit_surface = allowed_edit_surface_for_gap_route(route);
                if !edit_surface.is_empty() {
                    out.push_str(&format!("  edit surface: {}\n", edit_surface.join(", ")));
                }
            }
            // Verify + receipt commands
            if let Some(verify) = record.verification_commands.first() {
                out.push_str(&format!(
                    "  verify: {}\n",
                    crate::output::python_repair_card::human_verify_display(
                        root,
                        record.verify_cwd.as_deref(),
                        verify
                    )
                ));
            }
            if let Some(receipt) = record.receipt_command.as_deref() {
                out.push_str(&format!("  receipt: {receipt}\n"));
            }
            // must_not_change via shared fn
            let must_not_change = gap_record_packet_do_not_do(&record);
            if !must_not_change.is_empty() {
                out.push_str("  must not change:\n");
                for item in &must_not_change {
                    out.push_str(&format!("    - {item}\n"));
                }
            }
            out.push_str("  why actionable: complete-contract TypeScript finding — package root, runner, owner, oracle all resolved; no blocking limitation\n");
            out.push_str("  authority: preview_advisory_only\n");
        }
        maybe_record => {
            // Blocked — name the limitation, never emit a partial packet.
            // Only render this subsection if we have at least some preview
            // actionability data to surface (otherwise stay silent).
            let raw_why = evidence_value(finding, "why_not_actionable: ")
                .or_else(|| evidence_value(finding, "gap_state: "))
                .unwrap_or("TypeScript preview; repair packet not yet complete");
            let why =
                crate::output::preview_actionability::scope_qualified_why(finding, Some(raw_why))
                    .unwrap_or_else(|| raw_why.to_string());
            let next_capability = evidence_value(finding, "evidence_needed_to_promote: ")
                .unwrap_or("no further capability information");
            // #4105: when a record WAS projected but the shared validator kept
            // it ineligible, disclose the non-delegatable target shape so the
            // boundary stays visible without presenting a delegatable packet.
            let target_shape = maybe_record
                .as_ref()
                .and_then(|record| record.repair_route.as_ref())
                .and_then(|route| route.assertion_shape.as_deref())
                .filter(|shape| !shape.trim().is_empty());
            if explain && target_shape.is_none() {
                return;
            }
            out.push_str("\nTypeScript repair packet (advisory)\n");
            out.push_str("  status: not actionable\n");
            if !explain {
                out.push_str(&format!("  limitation: {why}\n"));
            }
            if let Some(shape) = target_shape {
                out.push_str(&format!("  target shape (not delegatable): {shape}\n"));
            }
            if !explain {
                out.push_str(&format!("  next capability needed: {next_capability}\n"));
            }
        }
    }
}

fn push_shared_preview_card(out: &mut String, card: &PreviewCardProjection) {
    out.push_str("\nPerl preview card (advisory)\n");
    out.push_str(&format!("  card version: {}\n", card.card_version));
    out.push_str(&format!(
        "  authority: {} ({}/{})\n",
        card.authority_boundary, card.language, card.language_status
    ));
    out.push_str(&format!("  surface scope: {}\n", card.surface_scope));
    out.push_str(&format!(
        "  public projection ready: {}\n",
        card.public_projection_ready
    ));
    out.push_str(&format!(
        "  public repair packet: {}\n",
        card.public_repair_packet
    ));
    out.push_str(&format!(
        "  repair packet ready: {}\n",
        card.repair_packet_ready
    ));
    out.push_str(&format!(
        "  agent packet ready: {}\n",
        card.agent_packet_ready
    ));
    out.push_str(&format!("  gate candidate: {}\n", card.gate_candidate));
    out.push_str(&format!("  badge candidate: {}\n", card.badge_candidate));
    out.push_str(&format!(
        "  RIPR Zero candidate: {}\n",
        card.ripr_zero_candidate
    ));
    out.push_str(&format!("  packet id: {}\n", card.packet_id));
    out.push_str(&format!("  canonical gap: {}\n", card.canonical_gap_id));
    out.push_str(&format!("  gap state: {}\n", card.gap_state));
    out.push_str(&format!("  changed owner: {}\n", card.changed_owner));
    out.push_str(&format!("  evidence class: {}\n", card.evidence_class));
    out.push_str(&format!("  repair route: {}\n", card.repair_route));
    out.push_str(&format!(
        "  current test evidence: {}\n",
        card.current_test_evidence
    ));
    out.push_str(&format!(
        "  missing discriminator: {}\n",
        card.missing_discriminator
    ));
    out.push_str(&format!(
        "  target test shape: {}\n",
        card.target_test_shape
    ));
    out.push_str(&format!(
        "  suggested location: {}\n",
        card.suggested_test_location
    ));
    out.push_str(&format!(
        "  suggested assertion: {}\n",
        card.suggested_assertion
    ));
    out.push_str(&format!(
        "  verify: {} ({})\n",
        card.verify_command, PREVIEW_VERIFY_STATUS
    ));
    out.push_str(&format!("  receipt: {}\n", PREVIEW_RECEIPT_STATUS));
    out.push_str(&format!("  confidence: {}\n", card.confidence));
    for raw_ref in &card.raw_evidence_refs {
        out.push_str("  raw evidence: ");
        push_preview_card_raw_ref(out, raw_ref);
        out.push('\n');
    }
    if !card.stop_if.is_empty() {
        out.push_str("  stop if:\n");
        for condition in &card.stop_if {
            out.push_str(&format!("    - {condition}\n"));
        }
    }
    if !card.must_not_change.is_empty() {
        out.push_str("  must not change:\n");
        for boundary in &card.must_not_change {
            out.push_str(&format!("    - {boundary}\n"));
        }
    }
    out.push_str("  limits:\n");
    for limit in &card.limits {
        out.push_str(&format!("    - {limit}\n"));
    }
}

fn push_preview_card_raw_ref(out: &mut String, raw_ref: &PreviewCardRawEvidenceRef) {
    out.push_str(&format!(
        "{} {}:{}",
        raw_ref.leg, raw_ref.file, raw_ref.line
    ));
    out.push_str(&format!(" ({})", raw_ref.kind));
    out.push_str(&format!(" source={}", raw_ref.source_id));
    out.push_str(&format!(" owner={}", raw_ref.owner));
    if let Some(sample) = &raw_ref.sample {
        out.push_str(&format!(" sample={sample}"));
    }
}

struct RepairPlacement<'a> {
    test_file: &'a str,
    test_name: &'a str,
    test_node_id: Option<&'a str>,
    verify_command: &'a str,
    verify_confidence: &'a str,
}

/// Returns a one-line hint explaining why a finding landed at its exposure
/// class (#2614). Only emitted for classes where the reasoning is non-obvious
/// from the class name alone. The hint restates the stage evidence that put
/// the finding in its class, so it must agree with the reach/observe lines
/// printed beneath it (F5-10).
/// Names the first incomplete stage instead of deferring to the full form
/// (#4379 rewalk W4): "partially complete — see full form" told a reader
/// nothing they could act on from the digest.
fn partial_path_hint(ripr: &RiprEvidence) -> &'static str {
    let incomplete = |stage: &crate::domain::StageEvidence| stage.state != StageState::Yes;
    // An Unknown stage is not established, so its hint says so rather than
    // stating the gap as fact (#4411 review).
    if incomplete(&ripr.infect) {
        if ripr.infect.state == StageState::Unknown {
            "a related test reaches this change, but static evidence cannot tell whether any test input tells the old and new behavior apart"
        } else {
            // Assertion-level on purpose (#10920 review): every
            // infection-weak producer establishes that the tests'
            // assertions cannot distinguish the versions, whether the
            // inputs fold equal (#8659), no input selects the changed
            // arm, or a relational sibling's comparison holds on both
            // versions (#10916) while the asserted values differ. An
            // input-level claim would misstate that last case.
            "a related test reaches this change, but no assertion tells the old and new behavior apart"
        }
    } else if incomplete(&ripr.propagate) {
        "a related test reaches this change, but the path from it to what the test checks is only partly traced"
    } else if incomplete(&ripr.reveal.observe) {
        if ripr.reveal.observe.state == StageState::Unknown {
            "a related test reaches this change, but whether its assertions observe the result is not established"
        } else {
            "a related test reaches this change, but its assertions observe the result only loosely"
        }
    } else {
        "a related test reaches this change, but the static evidence path is partially complete — see full form for details"
    }
}

/// Hint for a finding reached only by formatting a test-helper-built value
/// (#5334, RIPR-SPEC-0297): reach evidence only, so it names no weak oracle.
const HELPER_VALUE_REACH_ONLY_HINT: &str = "a related test formats a helper-built value, but ripr cannot tell whether its assertion observes this change";
/// Hint for a callee-only finding (#7003): its reach evidence disclaims
/// owner invocation, so the hint must not claim a reaching test. It agrees
/// with the reach line printed beneath it (F5-10) the way the
/// `NoStaticPath` hints do.
const NO_CALLING_TEST_HINT: &str = "no test is seen calling this change";
const UNESTABLISHED_REACH_HINT: &str = "test reach to this change is not established";
/// #15336: an `unrevealed` finding whose reach stage is weak sits under the
/// summary's "reached but not noticed" bucket, so a bare "not established"
/// contradicts it. Say what the weak reach is instead: a link by shared file
/// or name, with no test confirmed to reach the change. Only a proximity-only
/// reach summary supports that wording; any other weak reach keeps the bare
/// "not established" hint rather than naming a link the evidence lacks.
const UNREVEALED_WEAK_REACH_HINT: &str = "no test is confirmed to reach this change; related tests are linked only by a shared file or name";

/// Whether a weak reach stage comes from file or name proximity alone, read
/// from the producer's shared summary marker.
fn is_proximity_only_reach(reach: &crate::domain::StageEvidence) -> bool {
    reach.state == StageState::Weak
        && reach
            .summary
            .contains(crate::domain::PROXIMITY_ONLY_REACH_MARKER)
}

/// The macro the finding's "assertion not credited" note names, read back from
/// that note's leading `` `name!` `` so the hint and the refusal line below it
/// can never name different assertions (#8927).
fn refused_assertion_macro(finding: &Finding) -> Option<&str> {
    let note = evidence_value(finding, crate::domain::ASSERTION_NOT_CREDITED_PREFIX)?;
    let name = note.strip_prefix('`')?.split_once("!`")?.0;
    matches!(name, "assert_eq" | "assert").then_some(name)
}

/// The plain-words reason for a Python finding stopped by a pytest fixture
/// ripr does not read (#10979): names the test and the fixture, so the reader
/// knows which definition to open. Read back from the `unresolved_fixtures:`
/// evidence line the analyzer writes beside the limit it explains.
fn unresolved_fixture_hint(finding: &Finding) -> Option<String> {
    if finding.class != ExposureClass::StaticUnknown {
        return None;
    }
    let quoted = |prefix: &str| {
        let entry = evidence_value(finding, prefix)?;
        let (names, test) = entry.rsplit_once(" (")?;
        let names: Vec<String> = names.split(", ").map(|name| format!("`{name}`")).collect();
        Some((names, test.strip_suffix(')')?.to_string()))
    };
    if let Some((names, test)) = quoted("unresolved_fixtures: ") {
        let (noun, pronoun, verb) = if names.len() == 1 {
            ("fixture", "it supplies", "it passes")
        } else {
            ("fixtures", "they supply", "they pass")
        };
        return Some(format!(
            "test `{test}` takes pytest {noun} {} that ripr does not read, so it cannot tell what {pronoun}; open the {noun} to see whether {verb} the changed input",
            names.join(", ")
        ));
    }
    // Not a known fixture: a parametrized value whose `indirect=` ripr cannot
    // settle, which may still reach the test through a fixture of that name.
    let (names, test) = quoted("unsettled_indirect_params: ")?;
    let noun = if names.len() == 1 {
        "argument"
    } else {
        "arguments"
    };
    Some(format!(
        "test `{test}` parametrizes {noun} {} with an `indirect=` ripr cannot settle, so it cannot tell whether a fixture changes the value; check `indirect=` and any fixture of that name",
        names.join(", ")
    ))
}

fn classification_hint(
    class: &ExposureClass,
    ripr: &RiprEvidence,
    refused_macro: Option<&str>,
) -> Option<String> {
    let reveal = &ripr.reveal;
    // Every hint in these two classes can claim a reaching test. A weak or
    // otherwise unestablished reach cannot support that claim, including the
    // weak-discriminator shortcut (#7330). Callee-only evidence explicitly
    // disclaims owner invocation even if its state were inconsistent (#7003).
    let callee_only = is_callee_only_reach(&ripr.reach);
    if reach_claim_is_unsupported(class, ripr) {
        return Some(
            if callee_only {
                NO_CALLING_TEST_HINT
            } else if *class == ExposureClass::ReachableUnrevealed
                && is_proximity_only_reach(&ripr.reach)
            {
                UNREVEALED_WEAK_REACH_HINT
            } else {
                UNESTABLISHED_REACH_HINT
            }
            .to_string(),
        );
    }
    match class {
        ExposureClass::WeaklyExposed => {
            if reveal.discriminate.summary == crate::analysis::HELPER_VALUE_REACH_ONLY {
                // #5334: the assertion may well observe the change, so do
                // not say that it does not.
                Some(HELPER_VALUE_REACH_ONLY_HINT.to_string())
            } else if reveal.discriminate.state == StageState::Weak {
                // #4381: the shared missing-discriminator sentence lives in
                // output::gap_vocabulary; quote the constant, never re-type it.
                Some(crate::output::gap_vocabulary::MISSING_DISCRIMINATOR_SENTENCE.to_string())
            } else {
                Some(partial_path_hint(ripr).to_string())
            }
        }
        ExposureClass::ReachableUnrevealed => {
            if reveal.observe.summary == crate::domain::ASSERTION_CONTEXT_UNESTABLISHED {
                // A compound oracle can carry no established assertion
                // identity. Do not infer one from its probe family.
                let standard_macro = refused_macro.map_or_else(
                    || "the intended standard assertion macro".to_string(),
                    |name| format!("the standard `{name}!`"),
                );
                Some(format!(
                    "a related test asserts here, but ripr could not establish that the assertion runs and is {standard_macro}"
                ))
            } else if reveal.observe.state == StageState::No {
                Some(
                    "a related test reaches this change, but no assertion observes the changed behavior"
                        .to_string(),
                )
            } else {
                Some(partial_path_hint(ripr).to_string())
            }
        }
        ExposureClass::NoStaticPath => {
            if ripr.reach.state == StageState::No {
                Some("no related test was found that reaches this change".to_string())
            } else {
                Some("no static path from a related test to this change was found".to_string())
            }
        }
        // "reaches a sink" is a propagation claim: only a `yes` propagation
        // stage supports it (CodeRabbit review on #6796).
        ExposureClass::InfectionUnknown => Some(if ripr.propagate.state == StageState::Yes {
            "the change reaches something a test can check, but ripr could not tell which inputs would trigger it".to_string()
        } else {
            "ripr could not tell which inputs would trigger the change, and could not follow it to something a test can check"
                .to_string()
        }),
        ExposureClass::PropagationUnknown => Some(
            "ripr could not follow the changed value to something a test can check (a return value or side effect)"
                .to_string(),
        ),
        ExposureClass::StaticUnknown => {
            Some("the analysis could not determine a static exposure state".to_string())
        }
        ExposureClass::Exposed => None, // self-explanatory: strong oracle observes the change
    }
}

fn repair_placement_from_evidence(finding: &Finding) -> Option<RepairPlacement<'_>> {
    Some(RepairPlacement {
        test_file: evidence_value(finding, "suggested_test_file: ")?,
        test_name: evidence_value(finding, "suggested_test_name: ")?,
        test_node_id: evidence_value(finding, "suggested_test_node_id: "),
        verify_command: evidence_value(finding, "suggested_verify_command: ")?,
        verify_confidence: evidence_value(finding, "suggested_verify_command_confidence: ")?,
    })
}

fn evidence_value<'a>(finding: &'a Finding, prefix: &str) -> Option<&'a str> {
    finding
        .evidence
        .iter()
        .find_map(|entry| entry.strip_prefix(prefix))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn should_render_language_metadata(finding: &Finding) -> bool {
    finding
        .language
        .is_some_and(|language| language != LanguageId::Rust)
        || finding
            .language_status
            .is_some_and(|status| status != LanguageStatus::Stable)
        || finding.owner_kind.is_some()
}

mod changed_statement;
mod named_test;

#[cfg(test)]
mod classification_hint_tests;

#[cfg(test)]
mod trim_field_period_tests;

#[cfg(test)]
mod next_step_prefix_tests;

#[cfg(test)]
mod one_line_tests;

/// The label of the test a repair names: the one to edit, or the one a new
/// test goes beside (#22006).
fn suggested_test_label(finding: &Finding) -> &'static str {
    match crate::output::python_repair_card::python_new_test_beside(finding) {
        Some(_) => "add a new test beside",
        None => "suggested test",
    }
}

#[cfg(test)]
mod settle_step_tests;

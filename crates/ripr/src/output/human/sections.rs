use crate::config::RiprConfig;
use crate::domain::{
    CALLEE_ONLY_REACH_PREFIX, ExposureClass, Finding, LanguageId, LanguageStatus,
    MISSING_DISCRIMINATOR_VALUE_PREFIX, ProbeFamily, RelatedTestMiss, RiprEvidence, StageState,
};
use crate::output::agent_seam_packets::{
    allowed_edit_surface_for_gap_route, gap_record_packet_do_not_do,
    validate_agent_gap_record_packet,
};
use crate::output::next_step::reconcile_next_step;
use crate::output::path::display_path;
use crate::output::perl_preview_card::{PerlPreviewCard, PerlRawEvidenceRef, perl_preview_card};
use crate::output::preview_actionability::{
    PreviewActionability, PreviewRawEvidenceRef, preview_actionability_for,
};
use crate::output::python_repair_card::{
    PythonRepairCard, manual_python_raw, python_repair_card, rooted_pytest_action,
};
use crate::output::typescript_packet_projection::typescript_gap_record_for;
use crate::output::typescript_preview_card::{
    TypeScriptPreviewCard, bun_cross_language_advisory_packet, stable_byte_proof_mode,
    typescript_preview_card,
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
    if value.ends_with('.') && !value.ends_with("..") {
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

/// #9004: base-side evidence (`base_deleted`, `moved_or_renamed`) is never a
/// candidate edit target, so it must not read as an actionable warning. A
/// configured `warning` is shown as `note`; `off`, `info` and `note` are kept.
/// Display only: counts, JSON and classification are unchanged.
///
/// #15336: the same downgrade covers a reached-class finding whose reach the
/// evidence does not establish ([`reach_claim_is_unsupported`]): it is a
/// possible gap, not a confirmed one, so it must not read as a warning beside
/// a `Why` line that says no test is confirmed to reach the change. It applies
/// wherever this human finding renderer runs, `check` and `explain` alike, so
/// one finding never changes severity between the two.
fn display_severity(finding: &Finding, config: &RiprConfig) -> &'static str {
    let configured = config
        .severity_for_file(&finding.probe.location.file)
        .for_exposure(&finding.class);
    if (finding.source_currentness.is_base_side()
        || reach_claim_is_unsupported(&finding.class, &finding.ripr))
        && configured == crate::config::ConfigSeverity::Warning
    {
        crate::config::ConfigSeverity::Note.as_str()
    } else {
        configured.as_str()
    }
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

/// The digest label for the first missing entry: an observed advisory
/// check, the analyzer naming what it could not bind, or a missing check.
fn digest_missing_label(finding: &Finding, missing: &str) -> &'static str {
    if finding.class == ExposureClass::Exposed {
        "Check (observed, advisory)"
    } else if missing.starts_with(TYPED_STATIC_LIMITATION_PREFIX)
        || ((matches!(
            finding.class,
            ExposureClass::PropagationUnknown | ExposureClass::StaticUnknown
        ) || untraced_reach_weak_finding(finding))
            && finding.activation.missing_discriminators.is_empty())
    {
        "Analyzer limit"
    } else {
        "Missing check"
    }
}

/// The digest's one missing-evidence line as `(label, value)`.
fn digest_missing_entry(finding: &Finding) -> Option<(String, String)> {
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
    let missing = &super::evidence_lines::plain_default_missing_for(
        finding,
        &super::evidence_lines::plain_internal_wording(missing),
    );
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
    Some((label, value))
}

/// The plain-language `Why <class>: <reason>` line for a finding, shared by
/// the check digest and the `ripr explain` verdict so both give the same
/// reason in the same words. `None` when no hint applies or the digest's own
/// `Analyzer limit` line already states the reason.
pub(super) fn why_class_line(finding: &Finding) -> Option<String> {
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
    unresolved_fixture_hint(finding)
        .or_else(|| crate::domain::guard_refusal_digest_classification_hint(finding))
        .or_else(|| {
            classification_hint(&finding.class, &finding.ripr, refused_macro)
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

pub(crate) fn render_finding_digest_with_config(
    finding: &Finding,
    config: &RiprConfig,
    root: &Path,
) -> String {
    name_finding_language(finding, render_finding_digest_block(finding, config, root))
}

fn render_finding_digest_block(finding: &Finding, config: &RiprConfig, root: &Path) -> String {
    let mut out = String::new();
    let severity = display_severity(finding, config);
    out.push_str(&format!(
        "  File: {}:{}\n",
        crate::output::path::human_location_text(root, &finding.probe.location.file),
        finding.probe.location.line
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
    if let Some(gap) = &finding.canonical_gap {
        out.push_str(&format!(
            "  Gap ID (for scripts): {}\n",
            crate::output::human::cap_rendered_identity(&gap.id)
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
    out.push_str(&format!("  Changed behavior: {}\n", one_line(changed)));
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
            display_path(&test.file),
            test.line,
            test.name
        ));
    }
    if let Some(placement) = repair_placement_from_evidence(finding) {
        out.push_str(&format!("  Suggested test file: {}\n", placement.test_file));
        out.push_str(&format!("  Suggested test: {}\n", placement.test_name));
        if let Some(node_id) = placement.test_node_id {
            out.push_str(&format!("  Test node: {node_id}\n"));
        }
        if let Some(action) = rooted_pytest_action(finding, root) {
            out.push_str(&format!(
                "  Verify command (Bash): {action} ({})\n",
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
        let next_step = reconcile_next_step(finding);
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
        // #9373 item 1: explain the pipeline and its conservative tokens at
        // the bounded surface; full human and machine evidence stay unchanged.
        // #10481: after the first run the digest keeps one pointer line; the
        // definitions stay one flag away.
        if config.reports().human_legend() == crate::config::HumanLegend::Pointer {
            out.push_str(
                "    Terms: rerun with `--legend` for the stage, state and summary definitions\n",
            );
        } else {
            out.push_str(HUMAN_EVIDENCE_LEGEND);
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
        crate::analysis::finding_location_text(root, &finding.probe.location.file),
        finding.probe.location.line
    ))
}

pub(crate) fn render_finding_with_config(
    finding: &Finding,
    config: &RiprConfig,
    root: &Path,
    wording: JsonPointerWording,
) -> String {
    render_finding_with_shared_sections(finding, config, root, wording, None, None, true)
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
    files: Option<&[Option<std::path::PathBuf>]>,
    plain_repair_card_wording: bool,
) -> String {
    name_finding_language(
        finding,
        render_finding_block(
            finding,
            config,
            root,
            wording,
            shared,
            files,
            plain_repair_card_wording,
        ),
    )
}

fn render_finding_block(
    finding: &Finding,
    config: &RiprConfig,
    root: &Path,
    wording: JsonPointerWording,
    shared: Option<&super::shared::SharedSections>,
    files: Option<&[Option<std::path::PathBuf>]>,
    plain_repair_card_wording: bool,
) -> String {
    let mut out = String::new();
    let severity = display_severity(finding, config);
    out.push_str(&format!(
        "{} {}:{}\n",
        severity.to_ascii_uppercase(),
        // The shared finding-location owner (#5996): the header line an
        // agent joins against check JSON, MCP items and LSP packets.
        crate::analysis::finding_location_text(root, &finding.probe.location.file),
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
        out.push_str(&format!("  owner:  {owner}\n"));
    }
    if let Some(gap) = &finding.canonical_gap {
        out.push_str(&format!(
            "  gap id (for scripts): {}\n",
            crate::output::human::cap_rendered_identity(&gap.id)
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
        push_preview_actionability(&mut out, &actionability);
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
            // A gap-evidence stop always rides a named static limitation, whose
            // `Next:` line is specific; the generic stop-reason line would
            // compete with it.
            if *reason == crate::domain::StopReason::GapEvidenceUnresolved
                && finding.static_limit_kind.is_some()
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
        let (description, next) = [
            crate::domain::PYTHON_CALL_ARGUMENT_LIMIT,
            crate::domain::PYTHON_CASE_ID_LIMIT,
        ]
        .into_iter()
        .find(|(cause, _)| finding.missing.iter().any(|line| line.starts_with(cause)))
        .map(|(cause, next)| (std::borrow::Cow::Borrowed(cause), next))
        .unwrap_or_else(|| {
            (
                static_limit_kind.describe_for_family(&finding.probe.family),
                static_limit_kind.next_step(),
            )
        });
        out.push_str("\nStatic limitation\n");
        out.push_str(&format!(
            "  {} \u{2014} {}\n",
            static_limit_kind.as_str(),
            description
        ));
        out.push_str(&format!("  Next: {next}\n"));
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
        push_typescript_preview_card(&mut out, &card);
        // §PR8 (RIPR-SPEC-0088): surface the full work-packet field-note when
        // actionable, or the named limitation when blocked. Emitted after the
        // preview card so it reads as a separate operator-facing section.
        push_typescript_repair_packet_field_note(&mut out, finding);
        // ADR-0019 §83-86 bespoke path (Campaign 31 item 6): advisory-only,
        // hard-pinned to never flip an authority flag. See perl_preview_card.rs
        // `advisory_only_readiness()` + the invariant test. Decommissioned in
        // the post-Phase-B PR.
    } else if let Some(card) = perl_preview_card(finding) {
        push_perl_preview_card(&mut out, &card);
    } else if let Some(placement) = finding
        .is_candidate_actionable()
        .then(|| repair_placement_from_evidence(finding))
        .flatten()
    {
        // Base-side evidence names no candidate edit target (#3281), so it
        // gets no repair placement, as JSON omits one.
        out.push_str("\nRepair placement\n");
        out.push_str(&format!("  suggested file: {}\n", placement.test_file));
        out.push_str(&format!("  suggested test: {}\n", placement.test_name));
        if let Some(node_id) = placement.test_node_id {
            out.push_str(&format!("  pytest node: {node_id}\n"));
        }
        if finding.language == Some(LanguageId::Python) {
            if let Some(action) = rooted_pytest_action(finding, root) {
                out.push_str(&format!(
                    "  verify (Bash): {action} ({})\n",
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

fn push_preview_actionability(out: &mut String, actionability: &PreviewActionability) {
    out.push_str("\nPreview actionability\n");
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

fn push_python_repair_card(
    out: &mut String,
    card: &PythonRepairCard,
    finding: &Finding,
    root: &Path,
    plain_wording: bool,
) {
    out.push_str("\nPython repair card (preview/advisory)\n");
    out.push_str(&format!("  card version: {}\n", card.card_version));
    out.push_str(&format!("  canonical gap: {}\n", card.canonical_gap_id));
    out.push_str(&format!(
        "  authority: {} ({}/{})\n",
        card.authority_boundary, card.language, card.language_status
    ));
    out.push_str(&format!("  repair action: {}\n", card.repair_action));
    out.push_str(&format!("  changed owner: {}\n", card.changed_owner));
    out.push_str(&format!("  changed behavior: {}\n", card.changed_behavior));
    out.push_str(&format!(
        "  current test evidence: {}\n",
        card.current_test_evidence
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
        card.recommended_test_shape
    ));
    out.push_str(&format!(
        "  suggested assertion: {}\n",
        card.suggested_assertion
    ));
    out.push_str(&format!("  suggested file: {}\n", card.suggested_test_file));
    out.push_str(&format!("  suggested test: {}\n", card.suggested_test_name));
    if let Some(node_id) = &card.suggested_test_node_id {
        out.push_str(&format!("  pytest node: {node_id}\n"));
    }
    if let Some(action) = rooted_pytest_action(finding, root) {
        out.push_str(&format!(
            "  verify (Bash): {action} ({})\n",
            card.verify_command_confidence
        ));
    } else if let Some(raw) = manual_python_raw(finding) {
        out.push_str(&format!(
            "  suggested command (unverified; inspect and run from the selected root): {}\n",
            raw
        ));
    } else {
        out.push_str(
            "  verify: no verified command; select and run a project test from the selected root\n",
        );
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

fn push_typescript_preview_card(out: &mut String, card: &TypeScriptPreviewCard) {
    out.push_str("\nTypeScript preview card (advisory)\n");
    out.push_str(&format!("  card version: {}\n", card.card_version));
    out.push_str(&format!(
        "  authority: {} ({}/{})\n",
        card.authority_boundary, card.language, card.language_status
    ));
    out.push_str(&format!("  owner: {}\n", card.owner));
    if let Some(owner_kind) = &card.owner_kind {
        out.push_str(&format!("  owner kind: {owner_kind}\n"));
    }
    out.push_str(&format!("  changed behavior: {}\n", card.changed_behavior));
    if let Some(test) = &card.related_test {
        out.push_str(&format!(
            "  related test: {}:{} {}\n",
            test.file, test.line, test.name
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
        out.push_str(&format!("  verify: {command}\n"));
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
pub(crate) fn push_typescript_repair_packet_field_note(out: &mut String, finding: &Finding) {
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
                out.push_str(&format!("  source: {owner} at {file}:{line}\n"));
            }
            // Related test + oracle from repair_route
            if let Some(route) = &record.repair_route {
                if let Some(related) = &route.related_test {
                    out.push_str(&format!("  related test: {related}\n"));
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
                out.push_str(&format!("  verify: {verify}\n"));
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
            out.push_str("\nTypeScript repair packet (advisory)\n");
            out.push_str("  status: not actionable\n");
            out.push_str(&format!("  limitation: {why}\n"));
            // #4105: when a record WAS projected but the shared validator kept
            // it ineligible, disclose the non-delegatable target shape so the
            // boundary stays visible without presenting a delegatable packet.
            if let Some(shape) = maybe_record
                .as_ref()
                .and_then(|record| record.repair_route.as_ref())
                .and_then(|route| route.assertion_shape.as_deref())
                .filter(|shape| !shape.trim().is_empty())
            {
                out.push_str(&format!("  target shape (not delegatable): {shape}\n"));
            }
            out.push_str(&format!("  next capability needed: {next_capability}\n"));
        }
    }
}

fn push_perl_preview_card(out: &mut String, card: &PerlPreviewCard) {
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
        "  verify: {} (preview_fact_only_not_delegated)\n",
        card.verify_command
    ));
    out.push_str("  receipt: preview_available_not_delegated\n");
    out.push_str(&format!("  confidence: {}\n", card.confidence));
    for raw_ref in &card.raw_evidence_refs {
        out.push_str("  raw evidence: ");
        push_perl_raw_ref(out, raw_ref);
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

fn push_perl_raw_ref(out: &mut String, raw_ref: &PerlRawEvidenceRef) {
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

/// Whether the reach stage is callee-only evidence: every related test
/// exercises the seam's converted callee and none invokes the changed
/// owner. The summary prefix is the single-source marker shared with the
/// producer (`analysis::classify::reach`).
fn is_callee_only_reach(reach: &crate::domain::StageEvidence) -> bool {
    reach.summary.starts_with(CALLEE_ONLY_REACH_PREFIX)
}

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

/// Whether a finding sits in a class whose plain name claims a reaching test
/// ("partly noticed", "reached but not noticed") while its reach stage does
/// not establish one. The per-finding hint and the Summary line both ask
/// this, so they cannot disagree (#15295).
pub(in crate::output::human) fn reach_claim_is_unsupported(
    class: &ExposureClass,
    ripr: &RiprEvidence,
) -> bool {
    matches!(
        class,
        ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
    ) && (ripr.reach.state != StageState::Yes || is_callee_only_reach(&ripr.reach))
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
            if reveal.discriminate.state == StageState::Weak {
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

#[cfg(test)]
mod classification_hint_tests {
    fn classification_hint(class: &ExposureClass, ripr: &RiprEvidence) -> Option<String> {
        super::classification_hint(class, ripr, None)
    }
    use crate::domain::{
        ASSERTION_CONTEXT_UNESTABLISHED, CALLEE_ONLY_REACH_PREFIX, Confidence, ExposureClass,
        RevealEvidence, RiprEvidence, StageEvidence, StageState,
    };

    fn ripr(reach: StageState, observe: StageState) -> RiprEvidence {
        let stage = |state: StageState| StageEvidence::new(state, Confidence::Low, "fixture");
        RiprEvidence {
            reach: stage(reach),
            infect: stage(StageState::Yes),
            propagate: stage(StageState::Yes),
            reveal: RevealEvidence {
                observe: stage(observe),
                discriminate: stage(StageState::No),
            },
        }
    }

    fn callee_only_reach() -> StageEvidence {
        StageEvidence::new(
            StageState::Weak,
            Confidence::Low,
            format!("{CALLEE_ONLY_REACH_PREFIX}: observes_callee_outcome"),
        )
    }

    #[test]
    fn no_static_path_hint_names_the_missing_reach_not_an_output_trace() {
        let hint = classification_hint(
            &ExposureClass::NoStaticPath,
            &ripr(StageState::No, StageState::No),
        );
        assert_eq!(
            hint.as_deref(),
            Some("no related test was found that reaches this change")
        );
    }

    #[test]
    fn no_static_path_hint_without_missing_reach_does_not_claim_no_test() {
        let hint = classification_hint(
            &ExposureClass::NoStaticPath,
            &ripr(StageState::Weak, StageState::No),
        );
        assert_eq!(
            hint.as_deref(),
            Some("no static path from a related test to this change was found")
        );
    }

    #[test]
    fn reachable_unrevealed_hint_agrees_with_a_reaching_test() {
        let hint = classification_hint(
            &ExposureClass::ReachableUnrevealed,
            &ripr(StageState::Yes, StageState::No),
        );
        assert_eq!(
            hint.as_deref(),
            Some(
                "a related test reaches this change, but no assertion observes the changed behavior"
            )
        );
        let partial = classification_hint(
            &ExposureClass::ReachableUnrevealed,
            &ripr(StageState::Yes, StageState::Weak),
        );
        assert!(
            partial
                .as_deref()
                .is_some_and(|hint| !hint.contains("no related test")),
            "a reaching test must never be described as absent: {partial:?}"
        );
    }

    #[test]
    fn infection_unknown_hint_claims_a_sink_only_when_propagation_is_yes() {
        let mut evidence = ripr(StageState::Yes, StageState::Yes);
        evidence.propagate = StageEvidence::new(StageState::Yes, Confidence::Medium, "x");
        let reached = classification_hint(&ExposureClass::InfectionUnknown, &evidence);
        assert_eq!(
            reached.as_deref(),
            Some(
                "the change reaches something a test can check, but ripr could not tell which inputs would trigger it"
            )
        );
        for state in [StageState::Unknown, StageState::Weak, StageState::No] {
            evidence.propagate = StageEvidence::new(state.clone(), Confidence::Low, "x");
            let hint = classification_hint(&ExposureClass::InfectionUnknown, &evidence);
            assert!(
                hint.as_deref()
                    .is_some_and(|hint| !hint.contains("reaches a sink")),
                "{state:?}: {hint:?}"
            );
        }
    }

    #[test]
    fn weakly_exposed_hint_names_the_incomplete_stage() {
        // Rewalk W4: the boundary gap (infection weak, exact oracle present)
        // used to read "partially complete — see full form for details".
        let mut evidence = ripr(StageState::Yes, StageState::Yes);
        evidence.reveal.discriminate = StageEvidence::new(StageState::Yes, Confidence::High, "x");
        evidence.infect = StageEvidence::new(StageState::Weak, Confidence::Medium, "x");
        let hint = classification_hint(&ExposureClass::WeaklyExposed, &evidence);
        assert_eq!(
            hint.as_deref(),
            Some(
                // Assertion-level: the admitted relational case (#10916) has
                // asserted inputs that evaluate differently, so an
                // input-level claim would misstate the gap.
                "a related test reaches this change, but no assertion tells the old and new behavior apart"
            )
        );

        evidence.infect = StageEvidence::new(StageState::Yes, Confidence::High, "x");
        evidence.reveal.observe = StageEvidence::new(StageState::Weak, Confidence::Low, "x");
        let hint = classification_hint(&ExposureClass::WeaklyExposed, &evidence);
        assert_eq!(
            hint.as_deref(),
            Some(
                "a related test reaches this change, but its assertions observe the result only loosely"
            )
        );

        // Unknown is not established evidence, so the hint must not state
        // the gap as fact.
        evidence.reveal.observe = StageEvidence::new(StageState::Unknown, Confidence::Low, "x");
        let hint = classification_hint(&ExposureClass::WeaklyExposed, &evidence);
        assert_eq!(
            hint.as_deref(),
            Some(
                "a related test reaches this change, but whether its assertions observe the result is not established"
            )
        );
        evidence.reveal.observe = StageEvidence::new(StageState::Yes, Confidence::High, "x");
        evidence.infect = StageEvidence::new(StageState::Unknown, Confidence::Low, "x");
        let hint = classification_hint(&ExposureClass::WeaklyExposed, &evidence);
        assert_eq!(
            hint.as_deref(),
            Some(
                "a related test reaches this change, but static evidence cannot tell whether any test input tells the old and new behavior apart"
            )
        );
    }

    // #7003: a callee-only finding has no test seen calling the owner, so
    // no hint may claim "reaches this change" for it — not the
    // missing-discriminator sentence, not the partial-path hint, not the
    // unrevealed hint.
    #[test]
    fn callee_only_hint_never_claims_a_reaching_test() {
        let mut evidence = ripr(StageState::Weak, StageState::Yes);
        evidence.reach = callee_only_reach();
        evidence.reveal.discriminate = StageEvidence::new(StageState::Weak, Confidence::Low, "x");
        let hint = classification_hint(&ExposureClass::WeaklyExposed, &evidence);
        assert_eq!(hint.as_deref(), Some("no test is seen calling this change"));

        evidence.reveal.discriminate = StageEvidence::new(StageState::Yes, Confidence::High, "x");
        evidence.infect = StageEvidence::new(StageState::Weak, Confidence::Medium, "x");
        let hint = classification_hint(&ExposureClass::WeaklyExposed, &evidence);
        assert_eq!(hint.as_deref(), Some("no test is seen calling this change"));

        let mut unrevealed = ripr(StageState::Weak, StageState::No);
        unrevealed.reach = callee_only_reach();
        let hint = classification_hint(&ExposureClass::ReachableUnrevealed, &unrevealed);
        assert_eq!(hint.as_deref(), Some("no test is seen calling this change"));

        unrevealed.reveal.observe = StageEvidence::new(StageState::Weak, Confidence::Low, "x");
        let hint = classification_hint(&ExposureClass::ReachableUnrevealed, &unrevealed);
        assert_eq!(hint.as_deref(), Some("no test is seen calling this change"));
    }

    // #7055 A2: the unestablished-assertion arm is a reach claim ("a related
    // test asserts here") and must fall back for callee-only evidence the
    // same way the sibling `observe == No` arm does.
    #[test]
    fn callee_only_unestablished_assertion_falls_back_to_no_calling_test_hint() {
        let mut unrevealed = ripr(StageState::Weak, StageState::No);
        unrevealed.reach = callee_only_reach();
        unrevealed.reveal.observe = StageEvidence::new(
            StageState::No,
            Confidence::Low,
            ASSERTION_CONTEXT_UNESTABLISHED,
        );
        let hint = classification_hint(&ExposureClass::ReachableUnrevealed, &unrevealed);
        assert_eq!(hint.as_deref(), Some("no test is seen calling this change"));
        assert!(
            hint.as_deref()
                .is_some_and(|hint| !hint.contains("a related test asserts here")),
            "callee-only must not imply a reaching test: {hint:?}"
        );

        // Negative: owner-reaching unestablished assertion keeps the
        // assertion guidance without inventing a macro identity.
        let mut reaching = ripr(StageState::Yes, StageState::No);
        reaching.reveal.observe = StageEvidence::new(
            StageState::No,
            Confidence::Low,
            ASSERTION_CONTEXT_UNESTABLISHED,
        );
        let hint = classification_hint(&ExposureClass::ReachableUnrevealed, &reaching);
        assert_eq!(
            hint.as_deref(),
            Some(
                "a related test asserts here, but ripr could not establish that the assertion runs and is the intended standard assertion macro"
            )
        );
    }

    // #8927: a refused `assert!` on an effect probe must not be described as
    // the standard `assert_eq!`; the hint names the macro the refusal names.
    #[test]
    fn unestablished_assertion_hint_names_the_refused_macro() {
        let mut reaching = ripr(StageState::Yes, StageState::No);
        reaching.reveal.observe = StageEvidence::new(
            StageState::No,
            Confidence::Low,
            ASSERTION_CONTEXT_UNESTABLISHED,
        );
        let hint = super::classification_hint(
            &ExposureClass::ReachableUnrevealed,
            &reaching,
            Some("assert"),
        );
        assert_eq!(
            hint.as_deref(),
            Some(
                "a related test asserts here, but ripr could not establish that the assertion runs and is the standard `assert!`"
            )
        );
        let hint = super::classification_hint(
            &ExposureClass::ReachableUnrevealed,
            &reaching,
            Some("assert_eq"),
        );
        assert!(hint.is_some_and(|hint| hint.ends_with("the standard `assert_eq!`")));
    }

    // #15336: only a proximity-only weak reach names the shared file/name
    // link; another weak reach summary keeps the bare "not established" hint.
    #[test]
    fn unrevealed_weak_reach_names_the_link_only_for_proximity_summaries() {
        let mut evidence = ripr(StageState::Weak, StageState::No);
        evidence.reach = StageEvidence::new(
            StageState::Weak,
            Confidence::Low,
            "A test may reach this change through a helper ripr cannot trace",
        );
        assert_eq!(
            classification_hint(&ExposureClass::ReachableUnrevealed, &evidence).as_deref(),
            Some(super::UNESTABLISHED_REACH_HINT)
        );
        evidence.reach.summary =
            "No test is seen calling render; tests share only a name token".to_string();
        assert_eq!(
            classification_hint(&ExposureClass::ReachableUnrevealed, &evidence).as_deref(),
            Some(super::UNREVEALED_WEAK_REACH_HINT)
        );
        assert_eq!(
            classification_hint(&ExposureClass::WeaklyExposed, &evidence).as_deref(),
            Some(super::UNESTABLISHED_REACH_HINT)
        );
        // The marker alone is not enough: a ruled-out (`No`) reach keeps the
        // bare hint, and callee-only reach keeps its own.
        evidence.reach.state = StageState::No;
        assert_eq!(
            classification_hint(&ExposureClass::ReachableUnrevealed, &evidence).as_deref(),
            Some(super::UNESTABLISHED_REACH_HINT)
        );
        evidence.reach = callee_only_reach();
        assert_eq!(
            classification_hint(&ExposureClass::ReachableUnrevealed, &evidence).as_deref(),
            Some(super::NO_CALLING_TEST_HINT)
        );
    }

    // #7330: generic weak reach must not produce a "reaches this change" hint
    // through partial_path_hint (trait-shadow and similar weak_token_substring
    // witnesses).
    #[test]
    fn generic_weak_reach_never_claims_reaching_test_in_partial_path_hint() {
        let mut evidence = ripr(StageState::Weak, StageState::No);
        evidence.reach = StageEvidence::new(
            StageState::Weak,
            Confidence::Low,
            "No test is seen calling render; tests share only its file or a name token: render_is_empty",
        );
        for class in [
            ExposureClass::WeaklyExposed,
            ExposureClass::ReachableUnrevealed,
        ] {
            let hint = classification_hint(&class, &evidence);
            let expected = if class == ExposureClass::ReachableUnrevealed {
                super::UNREVEALED_WEAK_REACH_HINT
            } else {
                "test reach to this change is not established"
            };
            assert_eq!(hint.as_deref(), Some(expected), "{class:?}");
            assert!(
                hint.as_deref()
                    .is_none_or(|hint| !hint.contains("reaches this change")),
                "{class:?}: {hint:?}"
            );
        }
    }

    // #7330: weak discriminator evidence must not bypass weak reach.
    #[test]
    fn non_callee_weak_reach_with_weak_discriminator_does_not_claim_reach() {
        let mut evidence = ripr(StageState::Weak, StageState::Yes);
        evidence.reach = StageEvidence::new(
            StageState::Weak,
            Confidence::Low,
            "No test is seen calling discounted_total; tests share only its file or a name token: neighbour",
        );
        evidence.reveal.discriminate = StageEvidence::new(StageState::Weak, Confidence::Low, "x");
        let hint = classification_hint(&ExposureClass::WeaklyExposed, &evidence);
        assert_eq!(
            hint.as_deref(),
            Some("test reach to this change is not established")
        );
    }
}

#[cfg(test)]
mod trim_field_period_tests {
    use super::trim_field_period;

    #[test]
    fn strips_a_single_trailing_period() {
        assert_eq!(
            trim_field_period("add a co-located test so an assertion can notice if it is wrong."),
            "add a co-located test so an assertion can notice if it is wrong"
        );
    }

    #[test]
    fn keeps_ellipsis_and_abbreviation_dots() {
        // Gemini review on #8096: trim_end_matches('.') also ate ellipses.
        assert_eq!(
            trim_field_period("TypeScript preview advisory: ..."),
            "TypeScript preview advisory: ..."
        );
        assert_eq!(trim_field_period("ends with two.."), "ends with two..");
        assert_eq!(trim_field_period("no period"), "no period");
    }
}

#[cfg(test)]
mod next_step_prefix_tests {
    use super::next_step_prefix;

    #[test]
    fn nested_producer_label_renders_with_dash() {
        // #7755: "Next step: TypeScript preview advisory: ..." stacks two colons.
        assert_eq!(
            next_step_prefix("TypeScript preview advisory: changed behavior is observed"),
            "  Next step — "
        );
        assert_eq!(
            next_step_prefix("Static limit `unsupported_syntax`: malformed input"),
            "  Next step — "
        );
    }

    #[test]
    fn plain_prose_and_late_colon_keep_the_colon_form() {
        assert_eq!(
            next_step_prefix("add a co-located test that reaches the changed behavior"),
            "  Next step: "
        );
        // A colon deep in the sentence is prose, not a leading label.
        let late = format!(
            "verify the assertion observes the boundary: {}",
            "word ".repeat(12)
        );
        assert_eq!(next_step_prefix(&late), "  Next step: ");
    }
}

#[cfg(test)]
mod one_line_tests {
    use super::{LINE_BUDGET, one_line};

    #[test]
    fn one_line_closes_a_long_open_code_span_instead_of_dropping_it() {
        // #4411 review: cutting before a long span's backtick reduced
        // "see `xxxx…` then" to "see…".
        let text = format!("see `{}` then", "x".repeat(200));
        let rendered = one_line(&text);
        assert!(rendered.starts_with("see `xxxx"), "{rendered}");
        assert!(rendered.ends_with("…`"), "{rendered}");
        assert_eq!(rendered.matches('`').count() % 2, 0, "{rendered}");
    }

    #[test]
    fn one_line_truncates_at_a_word_boundary() {
        // Rewalk W4: the Python digest cut "places amount" to "places amo…".
        let text = format!("{} places amount at the boundary", "word ".repeat(34));
        let rendered = one_line(&text);
        assert!(rendered.ends_with("places…"), "{rendered}");
        assert!(rendered.chars().count() <= LINE_BUDGET + 1);
    }

    #[test]
    fn one_line_never_leaves_a_code_span_open() {
        // Rewalk (TypeScript): the safe-next-action reason ended
        // "the observed call input `discountedTotal(…" with an open span.
        let text = format!(
            "{}missing discriminator `amount == DISCOUNT_THRESHOLD` is absent",
            "word ".repeat(29)
        );
        let rendered = one_line(&text);
        assert_eq!(rendered.matches('`').count() % 2, 0, "{rendered}");
        assert!(rendered.ends_with("missing discriminator…"), "{rendered}");
    }

    #[test]
    fn one_line_cuts_an_unbroken_token_hard() {
        let rendered = one_line(&"x".repeat(LINE_BUDGET + 20));
        assert_eq!(rendered.chars().count(), LINE_BUDGET + 1);
        assert!(rendered.ends_with('…'));
    }
}

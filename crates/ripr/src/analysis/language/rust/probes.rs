//! Probe-family shaping and lexical changed-behavior extraction for the Rust adapter.
//!
//! This module owns the Rust-adapter-local lexical helpers that name a changed
//! `let` binding, mask comments/strings for token-safe scans, and attach
//! value-propagation / changed-binding-predicate evidence. Shared probe
//! production remains in `analysis::probes`; this file does not reimplement
//! family classification or index construction.
//!
//! Mixed reach, index, and diff-pipeline helpers stay in `rust/mod.rs` until
//! later RA slices.

use crate::analysis::diff::ChangedFile;
use crate::analysis::facts::RustIndex;
use crate::analysis::probes::{
    BindingValueResolution, ChangedBindingPredicateUse, ChangedBindingReturnFlow, ReturnFlowKind,
};
use crate::domain::{ExposureClass, Finding, Probe, StaticLimitKind, StopReason};

mod mask_memo;

/// RIPR-SPEC-0369: a changed line inside a `verus! { .. }` token tree is Verus
/// syntax, not Rust. The probe seeder already emits one `static_unknown` probe
/// per region; this names the limitation. It never changes the class, so the
/// finding stays non-actionable and no test is credited.
pub(super) fn apply_verus_macro_region_limit(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
    changed: &crate::analysis::diff::ChangedFile,
) {
    if probe.family != crate::domain::ProbeFamily::StaticUnknown
        || finding.class != ExposureClass::StaticUnknown
        || finding.static_limit_kind.is_some()
    {
        return;
    }
    let Some(facts) = crate::analysis::rust_index::find_file_facts(index, &changed.path) else {
        return;
    };
    // A removed-side probe carries the new-file coordinate of the deleted
    // line, so its region lives in the reconstructed old source at the line's
    // old-side number; an added-side probe is looked up in the new source.
    let removed_side = probe.after.is_none() && probe.before.is_some();
    let mut old_guard_facts: Option<Vec<crate::analysis::verus::VerusGuardFact>> = None;
    let (region, side, guard_line) = if removed_side {
        let before = probe.before.as_deref().unwrap_or_default().trim();
        let Some(old_line) = changed
            .removed_lines
            .iter()
            .find(|line| line.new_side_line == probe.location.line && line.text.trim() == before)
            .map(|line| line.line)
        else {
            return;
        };
        let Some(old_source) =
            crate::analysis::diff::reconstruct_old_source(&facts.source, changed)
        else {
            return;
        };
        old_guard_facts = Some(crate::analysis::verus::verus_guard_facts(&old_source));
        (
            crate::analysis::probes::verus_region_lines(&old_source, old_line),
            " of the old file",
            old_line,
        )
    } else {
        (
            crate::analysis::probes::verus_region_lines(&facts.source, probe.location.line),
            "",
            probe.location.line,
        )
    };
    let Some((start, end)) = region else {
        return;
    };
    let guard_facts = old_guard_facts
        .as_deref()
        .unwrap_or(facts.verus_guard_facts.as_slice());
    if let Some(guard) = crate::analysis::verus::guard_fact_at_line(guard_facts, guard_line) {
        name_verus_guard_fact(finding, guard, side);
        return;
    }
    name_verus_region(
        finding,
        start,
        end,
        side,
        (
            "the changed line is inside a `verus! { .. }` token tree, which ripr does not parse as Rust",
            "This change",
        ),
    );
}

/// #12006: repository mode has no changed line, so the one `static_unknown`
/// probe the repo seeder emits per `verus! { .. }` region is named by the
/// file's own index key. Same class gate as the diff path: it never changes
/// the class, so the finding stays non-actionable and credits no test.
pub(super) fn apply_verus_macro_region_limit_in_repo_file(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
    path: &std::path::Path,
) {
    if probe.family != crate::domain::ProbeFamily::StaticUnknown
        || finding.class != ExposureClass::StaticUnknown
        || finding.static_limit_kind.is_some()
    {
        return;
    }
    let Some(facts) = crate::analysis::rust_index::find_file_facts(index, path) else {
        return;
    };
    let Some((start, end)) =
        crate::analysis::probes::verus_region_lines(&facts.source, probe.location.line)
    else {
        return;
    };
    if let Some(guard) =
        crate::analysis::verus::guard_fact_at_line(&facts.verus_guard_facts, probe.location.line)
            .or_else(|| {
                if probe.location.line == start {
                    facts
                        .verus_guard_facts
                        .iter()
                        .find(|fact| fact.region_start_line == start && fact.region_end_line == end)
                } else {
                    None
                }
            })
    {
        name_verus_guard_fact(finding, guard, "");
        return;
    }
    name_verus_region(
        finding,
        start,
        end,
        "",
        (
            "this file holds a `verus! { .. }` token tree, which ripr does not parse as Rust",
            "This code",
        ),
    );
}

/// The shared limitation disclosure for a `verus! { .. }` region (RIPR-SPEC-0369).
fn name_verus_region(
    finding: &mut Finding,
    start: usize,
    end: usize,
    side: &str,
    (what, subject): (&str, &str),
) {
    finding.static_limit_kind = Some(StaticLimitKind::UnsupportedSyntax);
    finding.stop_reasons.push(StopReason::ProcMacroOpaque);
    finding.evidence.push(format!(
        "limitation: verus_macro_region_unsupported; {what}"
    ));
    finding.evidence.push(format!(
        "limitation_last_established_edge: `verus!` invocation spanning lines {start}-{end}{side}"
    ));
    finding.evidence.push(
        "limitation_first_unresolved_edge: Verus syntax inside the macro (enclosing function, spec/proof/exec mode and test reach)".to_string(),
    );
    finding
        .evidence
        .push("limitation_analyzer_route: analysis/verus-macro-region".to_string());
    finding.evidence.push(
        "limitation_non_claim: named analyzer limitation only; no test reach, assertion discrimination or specification adequacy is established or denied, and ripr does not run the verifier"
            .to_string(),
    );
    finding.recommended_next_step = Some(format!(
        "{subject} is inside `verus!`; ripr cannot judge it. Run the Verus verifier for spec and proof edits; no test is requested by this finding."
    ));
}

/// RIPR-SPEC-0374 (#10747): an admitted guard fact names the owner, mode,
/// clauses and trust boundary instead of the generic macro-region limit.
fn name_verus_guard_fact(
    finding: &mut Finding,
    guard: &crate::analysis::verus::VerusGuardFact,
    side: &str,
) {
    use crate::analysis::verus::{VerusItemMode, VerusTrustBoundary};
    finding.static_limit_kind = Some(StaticLimitKind::UnsupportedSyntax);
    finding.stop_reasons.push(StopReason::ProcMacroOpaque);
    finding.evidence.push(format!(
        "verus_guard_fact: owner={} mode={:?} parser={} trust={:?}",
        guard.owner_name, guard.mode, guard.parser_version, guard.trust
    ));
    finding.evidence.push(format!(
        "verus_guard_fact_region: `verus!` lines {}-{}{}",
        guard.region_start_line, guard.region_end_line, side
    ));
    finding.evidence.push(format!(
        "verus_guard_fact_header: lines {}-{} requires={} ensures={} recommends={}",
        guard.header_start_line,
        guard.header_end_line,
        guard.requires.len(),
        guard.ensures.len(),
        guard.recommends.len()
    ));
    finding.evidence.push(
        "limitation_non_claim: static guard-fact admission only; ripr does not run Verus or establish specification adequacy"
            .to_string(),
    );
    finding
        .evidence
        .push("limitation_analyzer_route: analysis/verus-dialect".to_string());
    let subject = match guard.mode {
        VerusItemMode::Proof => "This proof-function change",
        VerusItemMode::Spec => "This spec-function change",
        VerusItemMode::Exec => "This executable Verus item",
    };
    let trust_note = match guard.trust {
        VerusTrustBoundary::ExternalBody
        | VerusTrustBoundary::Assume
        | VerusTrustBoundary::Admit => {
            " Trusted or external-body semantics apply; ripr grants no checked-body verification credit."
        }
        VerusTrustBoundary::VerifierExternal => {
            " This item is verifier-external; strong syntax does not imply a checked body."
        }
        VerusTrustBoundary::Checked => "",
    };
    finding.recommended_next_step = Some(format!(
        "{subject} is bound to `{owner}` inside `verus!`.{trust_note} Run the Verus verifier; no test is requested by this finding.",
        owner = guard.owner_name,
        trust_note = trust_note
    ));
}

/// #8479: disclose the field-selector boundary without altering any proof leg.
pub(super) fn apply_rust_field_match_selector_limit(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
) {
    use crate::domain::{OracleStrength, RelationReason, SourceCurrentness, StageState};
    if finding.class != ExposureClass::WeaklyExposed
        || finding.static_limit_kind.is_some()
        || finding.source_currentness != SourceCurrentness::CandidateCurrent
        || finding.ripr.reach.state != StageState::Yes
        || finding.ripr.reveal.discriminate.state != StageState::Weak
        // Exact supported sibling inputs already establish a real missing arm.
        // Do not replace that producer evidence with an unresolved-value limit.
        || crate::domain::input_boundary_fact(
            &finding.activation.missing_discriminators,
            &probe.family,
        )
        .is_some()
        || !finding.oracle_related_tests().any(|test| {
            test.relation_reason == Some(RelationReason::DirectOwnerCall)
                && test.oracle_strength == OracleStrength::Strong
                && test.oracle.is_some()
        })
    {
        return;
    }
    let mut owners = index
        .functions()
        .iter()
        .filter(|owner| probe.owner.as_ref() == Some(&owner.id));
    let Some(owner) = owners.next() else {
        return;
    };
    if owners.next().is_some() {
        return;
    }
    let Some(selector) =
        crate::analysis::classify::unresolved_parameter_field_selector(probe, owner)
    else {
        return;
    };
    finding.static_limit_kind = Some(StaticLimitKind::RustFieldMatchSelectorUnresolved);
    finding.evidence.extend([
        format!("limitation_last_established_edge: owner parameter field `{selector}` is the changed tail match selector"),
        format!("limitation_first_unresolved_edge: `{selector}` value at the owner invocation and whether a related assertion observes that invocation's returned value"),
        "limitation_analyzer_route: analysis/rust-field-match-selector".to_string(),
        "limitation_non_claim: named analyzer limitation only; no coverage, test adequacy, gap absence, or same-invocation proof".to_string(),
    ]);
    finding.recommended_next_step = Some(format!(
        "Inspect `{selector}` at the existing owner call and whether a related assertion observes that call's returned value; add or strengthen a test only if that inspection identifies a missing observation."
    ));
}

/// #15320: a changed `match` arm whose input is computed inside the owner
/// (from a parameter, `self` or a local) and whose value reaches the owner's
/// returned result cannot be matched statically against a test's input. When a
/// related test already pins the owner exactly, another assertion would not
/// change the static result: name the arm-selection limit so no check surface
/// sends a repair loop after it. The gate lives in
/// `classify::computed_arm_input`; an arm whose value goes anywhere else keeps
/// its ordinary gap. The class and every proof leg stay as they are; the
/// repair-packet validator withholds the canonical gap for a typed limitation.
pub(super) fn apply_rust_computed_arm_input_limit(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
    changed: Option<&ChangedFile>,
) {
    use crate::domain::{SourceCurrentness, StageState};
    if finding.class != ExposureClass::WeaklyExposed
        || finding.static_limit_kind.is_some()
        || finding.source_currentness != SourceCurrentness::CandidateCurrent
        || finding.ripr.reach.state != StageState::Yes
        || finding.ripr.reveal.discriminate.state != StageState::Weak
        // A supported sibling input already establishes a real missing arm.
        || crate::domain::input_boundary_fact(
            &finding.activation.missing_discriminators,
            &probe.family,
        )
        .is_some()
        || finding.exact_owner_pin().is_none()
    {
        return;
    }
    let mut owners = index
        .functions()
        .iter()
        .filter(|owner| probe.owner.as_ref() == Some(&owner.id));
    let Some(owner) = owners.next() else {
        return;
    };
    if owners.next().is_some() {
        return;
    }
    // The pin every surface cites must compare the owner call's own result: a
    // strong assertion on state (`assert_eq!(limiter.budget, 10)`) beside a
    // direct call, or on a value derived from the call (`owner(..).len()`),
    // is not an exact assertion on what the arm returns.
    if !finding
        .exact_owner_pin()
        .and_then(|pin| pin.oracle.as_deref())
        .is_some_and(|oracle| {
            crate::analysis::classify::oracle_pins_owner_result(oracle, &owner.name)
        })
    {
        return;
    }
    // The arm's pattern must still take the inputs the exact pin discriminates:
    // a narrowed or widened pattern, or an ambiguous removed arm, is an
    // ordinary gap. The removed arm lines come from the diff, `probe.before`
    // is the paired old arm.
    let owner_end = owner.start_line + owner.body.lines().count();
    let removed_arm_lines = changed.map(|changed| {
        changed
            .removed_lines
            .iter()
            .filter(|line| {
                (owner.start_line..=owner_end).contains(&line.new_side_line)
                    && line.text.contains("=>")
            })
            .count()
    });
    if !crate::analysis::classify::arm_pattern_unchanged(probe, removed_arm_lines) {
        return;
    }
    let Some(computed) = crate::analysis::classify::computed_arm_input(probe, owner) else {
        return;
    };
    // A diff line at or before the `match` head (the scrutinee itself, or a
    // binding that feeds it) changes what selects every arm, so this is not
    // the "only the arm changed" case the limit names: an ordinary gap.
    // Without the diff the arm-pattern gate above has already returned.
    if changed.is_some_and(|changed| {
        changed
            .added_lines
            .iter()
            .chain(&changed.removed_lines)
            .any(|line| (owner.start_line..=computed.head_end_line).contains(&line.new_side_line))
    }) {
        return;
    }
    let scrutinee = computed.scrutinee;
    let scrutinee = scrutinee.split_whitespace().collect::<Vec<_>>().join(" ");
    let scrutinee = if scrutinee.chars().count() > 60 {
        format!("{}...", scrutinee.chars().take(57).collect::<String>())
    } else {
        scrutinee
    };
    finding.static_limit_kind = Some(StaticLimitKind::RustComputedArmInput);
    finding.evidence.extend([
        format!("limitation_last_established_edge: a related test calls `{}` directly with an exact assertion on its result", owner.name),
        format!("limitation_first_unresolved_edge: which arm the test inputs select, because the match input `{scrutinee}` is computed inside the owner"),
        "limitation_analyzer_route: analysis/rust-computed-arm-input".to_string(),
        "limitation_non_claim: named analyzer limitation only; no coverage, test adequacy, gap absence, or arm-selection proof".to_string(),
    ]);
    finding.recommended_next_step = Some(format!(
        "`{}` already has an exact assertion, but the changed arm's input (`{scrutinee}`) is computed inside the function, so ripr cannot tell statically which arm a test selects. Make sure one exact assertion uses inputs that take this arm (add one if none does) and check that it fails on the base revision; further tests will not change this static result.",
        owner.name
    ));
}

/// Name the bounded value-propagation limitation from #3215 without
/// pretending that syntax-first analysis proved the equality boundary.
///
/// This deliberately recognizes only a changed `let` binding whose value is
/// produced by `find`/`rfind` or `len_utf8`, normalized through `map_or`, and
/// whose same-owner body later compares that binding. Other helper, loop,
/// coercion, and data-flow shapes remain unchanged and fail closed as before.
pub(super) fn apply_rust_value_propagation_limit(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
) {
    if finding.class != ExposureClass::StaticUnknown
        || finding.static_limit_kind.is_some()
        || finding.oracle_related_tests().next().is_none()
    {
        return;
    }
    let Some((binding, rhs)) = changed_let_binding(&probe.expression) else {
        return;
    };
    let masked_rhs = mask_rust_comments_and_strings(rhs);
    if !masked_rhs.contains(".map_or(")
        || !(masked_rhs.contains(".find(")
            || masked_rhs.contains(".rfind(")
            || masked_rhs.contains(".len_utf8("))
    {
        return;
    }
    let Some(owner_id) = probe.owner.as_ref() else {
        return;
    };
    let Some(owner) = index
        .functions()
        .iter()
        .find(|function| &function.id == owner_id)
    else {
        return;
    };
    let Some(predicate) = find_value_propagation_predicate(&owner.body, binding) else {
        return;
    };

    finding.static_limit_kind = Some(StaticLimitKind::RustValuePropagationUnresolved);
    finding
        .stop_reasons
        .push(StopReason::PropagationEvidenceUnknown);
    finding.evidence.push(format!(
        "limitation_last_established_edge: changed binding `{binding}` uses `{rhs}`"
    ));
    finding.evidence.push(format!(
        "limitation_first_unresolved_edge: `{binding}` value propagation into equality predicate `{}`",
        predicate.trim()
    ));
    finding
        .evidence
        .push("limitation_analyzer_route: analysis/rust-value-propagation".to_string());
    finding.evidence.push(
        "limitation_non_claim: named analyzer limitation only; ripr does not confirm coverage or prescribe a repair test"
            .to_string(),
    );
}

/// The literal byte-length route (#9637) established this binding's operand
/// from exact test rows, so the syntax-only "unresolved" disclosure would
/// contradict it. Only that route's own derived-local fact qualifies: other
/// infection-Yes mechanisms keep the disclosure, and a miss here is the
/// conservative direction (the disclosure stays).
fn literal_length_resolves(finding: &Finding, relation: &ChangedBindingPredicateUse) -> bool {
    finding.ripr.infect.state == crate::domain::StageState::Yes
        && finding.activation.observed_values.iter().any(|fact| {
            fact.value.starts_with(&format!("{} = ", relation.binding))
                && fact.text.contains("immutable string literal")
                && (fact.text.ends_with("via as_bytes().len()")
                    || fact.text.ends_with("via first char len_utf8()"))
        })
}

/// Disclose a changed-binding predicate relation on the probe's finding.
/// The probe is predicate-shaped and classifies through the normal
/// predicate path; this only discloses the causal link (which binding and
/// initializer fed the predicate) and the operand-value limitation. It
/// never changes the class, adds a stop reason, or prescribes a repair —
/// the operand values stay unresolved until a later slice evaluates them.
pub(super) fn attach_changed_binding_predicate_evidence(
    finding: &mut Finding,
    relation: Option<&ChangedBindingPredicateUse>,
) {
    let Some(relation) = relation else {
        return;
    };
    // The relation names both causal values when the diff carries the
    // old initializer; the probe's before/after already hold them, and
    // the relation line states them together.
    let initializer_range = match finding.probe.before.as_deref() {
        Some(before) if before != relation.initializer => {
            format!("`{before}` -> `{}`", relation.initializer)
        }
        _ => format!("`{}`", relation.initializer),
    };
    finding.evidence.push(format!(
        "binding_predicate_relation: changed binding `{}` initializer {initializer_range} flows into predicate operand at line {} (changed `let {}` declared at line {})",
        relation.binding, relation.predicate_line, relation.binding, relation.binding_line
    ));
    if !literal_length_resolves(finding, relation)
        && let BindingValueResolution::Unresolved { earliest_operation } =
            &relation.value_resolution
    {
        // Neutral prefixes: this is a value disclosure on a
        // predicate-shaped finding, not a `static_limit_kind` record,
        // so it deliberately stays outside the structured
        // `limitation_*` evidence contract (#3294 review).
        finding.evidence.push(format!(
            "binding_predicate_value_unresolved: operand value of `{}` unresolved at earliest initializer operation `{}`",
            relation.binding, earliest_operation
        ));
        finding.evidence.push(
            "binding_predicate_non_claim: named analyzer limitation only; ripr does not confirm coverage or prescribe a repair test"
                .to_string(),
        );
    }
}

/// RIPR-SPEC-0357: name the flow from a changed `let` binding into the
/// returned expression. Disclosure only: the finding keeps its class and
/// stop reason, and the non-claim line says no value is evaluated.
pub(super) fn attach_changed_binding_return_evidence(
    finding: &mut Finding,
    flow: Option<&ChangedBindingReturnFlow>,
) {
    let Some(flow) = flow else {
        return;
    };
    let before_initializer = finding
        .probe
        .before
        .as_deref()
        .and_then(changed_let_binding)
        .filter(|(binding, _)| *binding == flow.binding)
        .map(|(_, initializer)| initializer);
    let initializer_range = match before_initializer {
        Some(before) if before != flow.initializer => {
            format!("`{before}` -> `{}`", flow.initializer)
        }
        _ => format!("`{}`", flow.initializer),
    };
    finding.evidence.push(format!(
        "binding_return_relation: changed binding `{}` initializer {initializer_range} reaches the returned expression `{}` at line {} as a {}",
        flow.binding,
        flow.return_expression,
        flow.return_line,
        flow.kind.label()
    ));
    if matches!(
        finding.class,
        ExposureClass::Exposed | ExposureClass::WeaklyExposed
    ) && matches!(
        flow.kind,
        ReturnFlowKind::Whole | ReturnFlowKind::TupleElement | ReturnFlowKind::StructField
    ) {
        return;
    }
    finding.evidence.push(
        "binding_return_non_claim: named analyzer limitation only; the binding value is not evaluated and no test is credited for the changed binding"
            .to_string(),
    );
}

/// Find an equality predicate that refers to the established binding after
/// its declaration. Comments, strings, member names, and later shadowing are
/// intentionally excluded so this limitation remains fail-closed.
pub(super) fn find_value_propagation_predicate<'a>(
    body: &'a str,
    binding: &str,
) -> Option<&'a str> {
    let masked = mask_rust_comments_and_strings(body);
    let mut established = false;
    let mut shadowed = false;
    for (line, masked_line) in body.lines().zip(masked.lines()) {
        let trimmed = masked_line.trim();
        if trimmed.starts_with("let ") {
            let is_binding_declaration = trimmed
                .split_once('=')
                .is_some_and(|(lhs, _)| contains_identifier_token(lhs, binding));
            if is_binding_declaration && established {
                shadowed = true;
            }
            established = is_binding_declaration || established;
            continue;
        }
        if shadowed || !established || !binding_equality_predicate(trimmed, binding) {
            continue;
        }
        let mut search = 0;
        while let Some(offset) = trimmed[search..].find(binding) {
            let start = search + offset;
            let before = trimmed[..start].chars().next_back();
            let after = trimmed[start + binding.len()..].chars().next();
            if !before.is_some_and(|ch| ch == '_' || crate::analysis::is_name_letter(ch))
                && !after.is_some_and(|ch| ch == '_' || crate::analysis::is_name_letter(ch))
                && !trimmed[..start].trim_end().ends_with('.')
            {
                return Some(line);
            }
            search = start.saturating_add(binding.len());
        }
    }
    None
}

fn binding_equality_predicate(line: &str, binding: &str) -> bool {
    if line.contains("!=") {
        return false;
    }
    let Some((left, right)) = line.split_once("==") else {
        return false;
    };
    let left = left
        .rsplit_once("&&")
        .or_else(|| left.rsplit_once("||"))
        .map_or(left, |(_, operand)| operand);
    let right = right
        .split_once("&&")
        .or_else(|| right.split_once("||"))
        .map_or(right, |(operand, _)| operand);
    [left, right].into_iter().any(|side| {
        let Some(start) = side.find(binding) else {
            return false;
        };
        let before = side[..start].chars().next_back();
        let after = side[start + binding.len()..].chars().next();
        !before.is_some_and(|ch| ch == '_' || crate::analysis::is_name_letter(ch) || ch == '.')
            && !after.is_some_and(|ch| ch == '_' || crate::analysis::is_name_letter(ch))
    })
}

/// A simple `let <ident> = <rhs>;` line. Shared by the #3271 limitation
/// and the #3294 binding-predicate relation so both agree on what a
/// changed binding is.
pub(crate) fn changed_let_binding(expression: &str) -> Option<(&str, &str)> {
    let text = expression.trim().trim_end_matches(';').trim();
    let rest = text.strip_prefix("let ")?;
    let (lhs, rhs) = rest.split_once('=')?;
    let binding = lhs.trim().strip_prefix("mut ").unwrap_or(lhs.trim());
    if binding.is_empty()
        || !binding
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
    {
        return None;
    }
    Some((binding, rhs.trim()))
}

fn contains_identifier_token(text: &str, ident: &str) -> bool {
    text.split(|ch: char| !crate::analysis::is_name_letter(ch) && ch != '_')
        .any(|token| token == ident)
}

/// `text` with Rust comments and string literals blanked, every byte offset
/// and newline kept. Answered through a per-thread memo of recent long
/// texts: every seam of an owner masks the same owner body (#15189).
pub(crate) fn mask_rust_comments_and_strings(text: &str) -> String {
    mask_memo::masked(text, scan_rust_comments_and_strings)
}

/// `text` with only its Rust comments blanked: string and char literals
/// are skipped over (a `//` inside one is not a comment) but kept
/// verbatim, every byte offset and newline kept. Pairs with
/// [`mask_rust_comments_and_strings`] when a scan must find punctuation on
/// the fully masked text but read code, literals included, back (#18009).
pub(crate) fn mask_rust_comments(text: &str) -> String {
    scan_rust_comments(text, false)
}

/// The uncached masking pass behind [`mask_rust_comments_and_strings`].
fn scan_rust_comments_and_strings(text: &str) -> String {
    scan_rust_comments(text, true)
}

/// Blank comments, and string and char literals too when `blank_literals`.
fn scan_rust_comments(text: &str, blank_literals: bool) -> String {
    let bytes = text.as_bytes();
    let mut masked = bytes.to_vec();
    let mut index = 0usize;
    let mut block_depth = 0usize;

    while index < bytes.len() {
        if block_depth > 0 {
            if starts_with_bytes(bytes, index, b"/*") {
                mask_non_newline_bytes(&mut masked, index, index.saturating_add(2));
                block_depth = block_depth.saturating_add(1);
                index = index.saturating_add(2);
            } else if starts_with_bytes(bytes, index, b"*/") {
                mask_non_newline_bytes(&mut masked, index, index.saturating_add(2));
                block_depth = block_depth.saturating_sub(1);
                index = index.saturating_add(2);
            } else {
                mask_non_newline_bytes(&mut masked, index, index.saturating_add(1));
                index = index.saturating_add(1);
            }
            continue;
        }

        if starts_with_bytes(bytes, index, b"//") {
            let end = bytes[index..]
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(bytes.len(), |offset| index + offset);
            mask_non_newline_bytes(&mut masked, index, end);
            index = end;
            continue;
        }

        if starts_with_bytes(bytes, index, b"/*") {
            mask_non_newline_bytes(&mut masked, index, index.saturating_add(2));
            block_depth = 1;
            index = index.saturating_add(2);
            continue;
        }

        if let Some(end) = rust_raw_string_literal_end(bytes, index) {
            if blank_literals {
                mask_non_newline_bytes(&mut masked, index, end);
            }
            index = end;
            continue;
        }

        // A char literal (`'"'`, `'\''`, `'a'`) is masked as one unit so its
        // quote is never read as a string start; a lifetime (`'a`) has no
        // closing quote and is left alone.
        if bytes[index] == b'\'' {
            if let Some(end) = crate::analysis::extract::mask::char_literal_close(bytes, index)
                .map(|close| close + 1)
            {
                if blank_literals {
                    mask_non_newline_bytes(&mut masked, index, end);
                }
                index = end;
            } else {
                index = index.saturating_add(1);
            }
            continue;
        }

        if bytes[index] == b'"' {
            let end = rust_string_literal_end(bytes, index);
            if blank_literals {
                mask_non_newline_bytes(&mut masked, index, end);
            }
            index = end;
            continue;
        }

        index = index.saturating_add(1);
    }

    match String::from_utf8(masked) {
        Ok(value) => value,
        Err(_) => text.to_string(),
    }
}

/// Blank the content of char and byte-char literals, keeping the quotes and
/// every byte offset. `mask_rust_comments_and_strings` deliberately leaves
/// them alone (a `'"'` there opens a string), so a scan that must not read
/// `';'` or `'{'` as punctuation runs this first (#10228).
pub(crate) fn mask_rust_char_literals(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('\'') {
        return std::borrow::Cow::Borrowed(text);
    }
    let bytes = text.as_bytes();
    let mut masked = bytes.to_vec();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'\''
            && let Some(close) = rust_char_literal_close(bytes, index)
        {
            mask_non_newline_bytes(&mut masked, index.saturating_add(1), close);
            index = close.saturating_add(1);
            continue;
        }
        index = index.saturating_add(1);
    }
    std::borrow::Cow::Owned(String::from_utf8(masked).unwrap_or_else(|_| text.to_string()))
}

fn starts_with_bytes(bytes: &[u8], index: usize, needle: &[u8]) -> bool {
    bytes
        .get(index..index.saturating_add(needle.len()))
        .is_some_and(|candidate| candidate == needle)
}

fn mask_non_newline_bytes(bytes: &mut [u8], start: usize, end: usize) {
    let bounded_end = end.min(bytes.len());
    for byte in bytes.iter_mut().take(bounded_end).skip(start) {
        if *byte != b'\n' {
            *byte = b' ';
        }
    }
}

/// Index of the closing quote when `start` opens a char or byte-char literal
/// (`'x'`, `'\n'`, `'\''`, `'\x41'`, `'\u{1F600}'`), `None` for a lifetime or
/// label (`'a`, `'outer:`), which has no closing quote right after one
/// character.
fn rust_char_literal_close(bytes: &[u8], start: usize) -> Option<usize> {
    let body = start.saturating_add(1);
    let first = *bytes.get(body)?;
    let close = if first == b'\\' {
        match *bytes.get(body.saturating_add(1))? {
            b'x' => body.saturating_add(4),
            b'u' => {
                let open = body.saturating_add(2);
                if bytes.get(open) != Some(&b'{') {
                    return None;
                }
                let end = bytes
                    .get(open..)?
                    .iter()
                    .take(10)
                    .position(|byte| *byte == b'}')?;
                open.saturating_add(end).saturating_add(1)
            }
            _ => body.saturating_add(2),
        }
    } else if first == b'\'' || first == b'\n' {
        return None;
    } else {
        let width = match first {
            0x00..=0x7f => 1,
            0xc0..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf7 => 4,
            _ => return None,
        };
        body.saturating_add(width)
    };
    (bytes.get(close) == Some(&b'\'')).then_some(close)
}

fn rust_string_literal_end(bytes: &[u8], start: usize) -> usize {
    let mut index = start.saturating_add(1);
    let mut escaped = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if escaped {
            escaped = false;
        } else if byte == b'\\' {
            escaped = true;
        } else if byte == b'"' {
            return index.saturating_add(1);
        }
        index = index.saturating_add(1);
    }
    bytes.len()
}

fn rust_raw_string_literal_end(bytes: &[u8], start: usize) -> Option<usize> {
    let prefix_len = if bytes.get(start) == Some(&b'r') {
        1
    } else if bytes.get(start) == Some(&b'b') && bytes.get(start.saturating_add(1)) == Some(&b'r') {
        2
    } else {
        return None;
    };

    let mut delimiter = start.saturating_add(prefix_len);
    let mut hashes = 0usize;
    while bytes.get(delimiter) == Some(&b'#') {
        hashes = hashes.saturating_add(1);
        delimiter = delimiter.saturating_add(1);
    }
    if bytes.get(delimiter) != Some(&b'"') {
        return None;
    }

    let mut index = delimiter.saturating_add(1);
    while index < bytes.len() {
        if bytes[index] == b'"' {
            let suffix_start = index.saturating_add(1);
            let suffix_end = suffix_start.saturating_add(hashes);
            if suffix_end <= bytes.len()
                && bytes[suffix_start..suffix_end]
                    .iter()
                    .all(|byte| *byte == b'#')
            {
                return Some(suffix_end);
            }
        }
        index = index.saturating_add(1);
    }

    Some(bytes.len())
}

#[cfg(test)]
mod tests;

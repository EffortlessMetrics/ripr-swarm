use super::super::rust_index::{FunctionSummary, TestSummary};
use super::boundary_pairing::SAME_TEST_PAIRING_MISSING;
use super::mask_pin::MASK_BITS_UNEXERCISED;
use super::operand_pin::FIELD_PINNED_EQUAL_TO_OPERAND;
use super::panic_text_change::PANIC_TEXT_UNREAD;
use super::reveal::wrapper_error_seam_expression;
use crate::domain::*;
use crate::value_origins::LocatedActivationEvidence as ActivationEvidence;

pub(in crate::analysis) fn ensure_unknown_stop_reason(
    class: &ExposureClass,
    stop_reasons: &mut Vec<StopReason>,
) {
    if class.requires_stop_reason()
        && stop_reasons.is_empty()
        && let Some(reason) = StopReason::for_unknown_class(class)
    {
        stop_reasons.push(reason);
    }
}

pub(in crate::analysis) fn classify(
    reach: &StageEvidence,
    infect: &StageEvidence,
    propagate: &StageEvidence,
    observe: &StageEvidence,
    discriminate: &StageEvidence,
    probe: &Probe,
) -> ExposureClass {
    if matches!(probe.family, ProbeFamily::StaticUnknown) {
        return ExposureClass::StaticUnknown;
    }
    if reach.state == StageState::No {
        return ExposureClass::NoStaticPath;
    }
    if infect.state == StageState::Unknown || infect.state == StageState::Opaque {
        return ExposureClass::InfectionUnknown;
    }
    if propagate.state == StageState::Unknown || propagate.state == StageState::Opaque {
        return ExposureClass::PropagationUnknown;
    }
    if observe.state == StageState::No {
        return ExposureClass::ReachableUnrevealed;
    }
    if reach.state == StageState::Yes
        && discriminate.state == StageState::Yes
        && infect.state == StageState::Yes
        && propagate.state == StageState::Yes
    {
        ExposureClass::Exposed
    } else {
        ExposureClass::WeaklyExposed
    }
}

/// Maximum headline confidence permitted for a given per-stage `Confidence`
/// marker.  `High` and `Medium` return `1.0` so genuine all-Yes/Medium
/// exposures are never suppressed.  Only `Low` and `Unknown` stages produce a
/// real ceiling, capping an over-stated aggregate score without affecting the
/// classification at all.
fn confidence_ceiling(c: &Confidence) -> f32 {
    match c {
        Confidence::High | Confidence::Medium => 1.0,
        Confidence::Low => 0.66,
        Confidence::Unknown => 0.50,
    }
}

pub(in crate::analysis) fn confidence_score(
    reach: &StageEvidence,
    infect: &StageEvidence,
    propagate: &StageEvidence,
    observe: &StageEvidence,
    discriminate: &StageEvidence,
    class: &ExposureClass,
) -> f32 {
    let stages = [reach, infect, propagate, observe, discriminate];
    let mut score = 0.0;
    for stage in &stages {
        score += match stage.state {
            StageState::Yes => 0.2,
            StageState::Weak => 0.12,
            StageState::Unknown => 0.07,
            StageState::Opaque => 0.05,
            StageState::No => 0.02,
            StageState::NotApplicable => 0.1,
        };
    }
    if matches!(
        class,
        ExposureClass::NoStaticPath | ExposureClass::ReachableUnrevealed
    ) {
        score = (score + 0.15_f32).min(0.95_f32);
    }
    // Cap the headline score by the weakest contributing stage's per-stage
    // Confidence ceiling (RIPR-SPEC-0109).  Applied AFTER the +0.15 bump so
    // it can only lower, never raise.  High/Medium stages → cap = 1.0 (no
    // effect); Low → cap = 0.66; Unknown → cap = 0.50.
    let cap = stages
        .iter()
        .map(|s| confidence_ceiling(&s.confidence))
        .fold(1.0_f32, f32::min);
    (score.min(cap) * 100.0).round() / 100.0
}

pub(in crate::analysis) fn missing_evidence(
    probe: &Probe,
    class: &ExposureClass,
    infect: &StageEvidence,
    observe: &StageEvidence,
    discriminate: &StageEvidence,
    activation: &ActivationEvidence,
) -> Vec<String> {
    let mut missing = Vec::new();
    // A related assertion exists but is not credited: saying no assertion
    // or oracle was detected would contradict the refusal it replaces.
    let refused_context = observe.summary == super::ASSERTION_CONTEXT_UNESTABLISHED;
    if refused_context {
        missing.push(observe.summary.clone());
    }
    match class {
        ExposureClass::Exposed => {}
        ExposureClass::NoStaticPath => {
            missing.push("No static test path reaches the changed owner".to_string())
        }
        ExposureClass::ReachableUnrevealed if refused_context => {}
        ExposureClass::ReachableUnrevealed => missing.push(
            "No detected assertion observes the changed value, error, field, or effect".to_string(),
        ),
        ExposureClass::InfectionUnknown => missing.push(infect.summary.clone()),
        ExposureClass::PropagationUnknown => missing.push(
            "No clear propagation path from changed behavior to an observable sink".to_string(),
        ),
        ExposureClass::StaticUnknown => missing.push(
            "Syntax-first analysis cannot classify this change; inspect the changed behavior and its existing tests"
                .to_string(),
        ),
        ExposureClass::WeaklyExposed => {}
    }
    // #12414: a Predicate finding that already names a missing input — the
    // equality boundary or an inserted guard's domain — carries no extra
    // generic line; the typed shape, not a `==` string match, decides.
    if matches!(probe.family, ProbeFamily::Predicate)
        && infect.state != StageState::Yes
        && !super::infection::is_opaque_boundary_input(infect)
        && !activation.missing_discriminators.iter().any(|fact| {
            matches!(
                fact.shape,
                DiscriminatorShape::Boundary | DiscriminatorShape::GuardDomain
            )
        })
    {
        missing.push("No detected boundary input for the changed predicate".to_string());
    }
    // #5334: a helper-value-only route names its own gap below; its oracle
    // was found, so "no oracle was detected" would be false.
    if observe.state != StageState::Yes
        && !refused_context
        && observe.summary != super::reveal::HELPER_VALUE_REACH_ONLY_OBSERVE
    {
        missing.push("No relevant oracle was detected".to_string());
    }
    if discriminate.state != StageState::Yes {
        if discriminate.summary == super::reveal::HELPER_VALUE_REACH_ONLY {
            missing.push(super::reveal::HELPER_VALUE_REACH_ONLY_MISSING.to_string());
        } else if matches!(
            probe.family,
            ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
        ) && wrapper_error_seam_expression(&[probe.expression.as_str()])
        {
            // #3700 (final consolidation): for a wrapper error seam the
            // typed static limitation — not an exact-variant prescription —
            // is the honest outcome. The witnesses may already
            // downcast-and-pin the variant; what ripr cannot statically
            // establish is whether the boxed conversion carries that variant.
            missing.push(
                "Typed static limitation (wrapper_error_binding_unresolved): the wrapper error conversion's variant binding is not statically established"
                    .to_string(),
            );
        } else if matches!(probe.family, ProbeFamily::ErrorPath) {
            missing.push("No exact error variant discriminator was detected".to_string());
        } else if discriminate.summary.contains(SAME_TEST_PAIRING_MISSING)
            || discriminate.summary.contains(FIELD_PINNED_EQUAL_TO_OPERAND)
            || discriminate.summary.contains(MASK_BITS_UNEXERCISED)
            || discriminate.summary.contains(PANIC_TEXT_UNREAD)
        {
            missing.push(discriminate.summary.clone());
        } else {
            missing.push("No strong discriminator was detected".to_string());
        }
    }
    missing.extend(
        activation
            .missing_discriminators
            .iter()
            .map(|fact| format!("{MISSING_DISCRIMINATOR_VALUE_PREFIX}{}", fact.value)),
    );
    missing.sort();
    missing.dedup();
    missing
}

/// A changed item-level compile-time assertion: `const _: () = assert!(..)`
/// (also `assert_eq!`/`assert_ne!`/`debug_assert!` forms) or the
/// `static_assertions` `const_assert*!` macros, bare or path-qualified. The
/// match is on the written text only. A bare name may denote a local macro;
/// this check does not resolve the invocation or verify its behavior.
pub(super) fn is_compile_time_assertion(expression: &str) -> bool {
    let text = expression.trim_start();
    // #15933: `compile_error!(..)` is the build-time refusal itself.
    if crate::analysis::probes::is_compile_error_line(text) {
        return true;
    }
    if let Some(rest) = text.strip_prefix("const _") {
        let Some((_, value)) = rest.split_once('=') else {
            return false;
        };
        let value = value.trim_start();
        let value = value.strip_prefix('{').map_or(value, str::trim_start);
        return ["assert!", "assert_eq!", "assert_ne!", "debug_assert!"]
            .iter()
            .any(|macro_call| value.starts_with(macro_call));
    }
    let name = text.strip_prefix("static_assertions::").unwrap_or(text);
    let ident_end = name
        .find(|character: char| !(crate::analysis::is_name_letter(character) || character == '_'))
        .unwrap_or(name.len());
    matches!(
        &name[..ident_end],
        "const_assert" | "const_assert_eq" | "const_assert_ne"
    ) && name[ident_end..].starts_with('!')
}

/// #11549 / #12174: the probe label of a changed `unsafe fn` or of an `unsafe`
/// block holding an unchecked assumption, only for `static_unknown` probes.
/// The shape extractor owns the parsing.
pub(in crate::analysis) fn is_unsafe_obligation(probe: &Probe) -> bool {
    matches!(probe.family, ProbeFamily::StaticUnknown)
        && (probe.expression.starts_with("unsafe fn ")
            || probe.expression == crate::analysis::syntax::ra::UNCHECKED_ASSUMPTION_LABEL)
}

/// #16302: a classified probe that replaced an enclosing `unsafe fn` or
/// unchecked-assumption boundary's finding on its line (#15348) carries that
/// boundary's `unsafe_obligation` stop reason. It is a note only: the
/// contract marks the reason as not changing classification, so the class,
/// stages and gap stay what the probe's own evidence gives.
pub(in crate::analysis) fn carry_enclosing_unsafe_obligation(finding: &mut Finding) {
    if !finding.stop_reasons.contains(&StopReason::UnsafeObligation) {
        finding.stop_reasons.push(StopReason::UnsafeObligation);
        finding
            .stop_reasons
            .sort_by(|a, b| a.as_str().cmp(b.as_str()));
    }
}

/// Typed spellings of the substring heuristics that mark related-test bodies or
/// probe expressions as opaque before any value on them is read as an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AssertKind {
    FixtureMention,
    BuilderMention,
    ArbGeneratorMention,
    AsyncKeyword,
    SpawnKeyword,
    AwaitKeyword,
}

impl AssertKind {
    const TEST_BODY_SIGNALS: &'static [(Self, &'static str)] = &[
        (Self::FixtureMention, "fixture"),
        (Self::BuilderMention, "builder"),
        (Self::ArbGeneratorMention, "arb_"),
    ];
    const EXPRESSION_SIGNALS: &'static [(Self, &'static str)] = &[
        (Self::AsyncKeyword, "async"),
        (Self::SpawnKeyword, "spawn"),
        (Self::AwaitKeyword, "await"),
    ];

    /// The test-body signals match whole name segments (#20534), as the
    /// expression signals below do: `load_fixture`, `fixtures`,
    /// `Request::builder()` and `arb_u32` count; `prefixture`, `rebuilder`
    /// and `carb_count` do not. Spelling stays case-sensitive, as it was.
    ///
    /// The body is not masked. A related-test body can be Rust, Python or
    /// TypeScript, and the Rust masker does not know the other languages'
    /// quoting, so masking could hide a real fixture call. A mention in a
    /// string or comment therefore still counts; the reason it adds is a
    /// note that never changes a finding's class.
    fn matches_in_test_body(body: &str) -> bool {
        // The substring test is the cheap filter: no needle, no match.
        if !Self::TEST_BODY_SIGNALS
            .iter()
            .any(|(_, needle)| body.contains(needle))
        {
            return false;
        }
        body.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .filter(|token| !token.is_empty())
            .any(Self::token_is_test_body_signal)
    }

    fn token_is_test_body_signal(token: &str) -> bool {
        Self::TEST_BODY_SIGNALS.iter().any(|(kind, needle)| {
            if !token.contains(needle) {
                return false;
            }
            match kind {
                // `arb_` names a generator by prefix: the `arb` segment
                // must be followed by more of the name.
                Self::ArbGeneratorMention => token.starts_with("arb_") || token.contains("_arb_"),
                _ => name_segments(token).into_iter().any(|segment| {
                    segment
                        .strip_prefix(needle)
                        .is_some_and(|rest| rest.is_empty() || rest == "s")
                }),
            }
        })
    }

    /// The expression signals match whole name segments (#14875): an
    /// identifier is split at `_` and at lower-to-upper case steps, and a
    /// segment must equal `async`, `await` or `spawn` (or be `asyncio`).
    /// `async move`, `.await`, `spawn_blocking`, `async_trait`, `spawnSync`
    /// and `asyncio.run` count; `respawn_limit`, `awaiting_ack`,
    /// `asynchronous_mode` and a `"async"` string or comment do not.
    fn matches_in_expression(expression: &str) -> bool {
        let masked = crate::analysis::extract::mask_comments_and_strings(expression);
        masked
            .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
            .flat_map(name_segments)
            .any(|segment| {
                segment.eq_ignore_ascii_case("asyncio")
                    || Self::EXPRESSION_SIGNALS
                        .iter()
                        .any(|(_, needle)| segment.eq_ignore_ascii_case(needle))
            })
    }
}

/// The `_`- and case-separated segments of one identifier:
/// `spawn_blocking` is `spawn`, `blocking`; `readFileAsync` is `read`,
/// `File`, `Async`.
pub(super) fn name_segments(token: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    for part in token.split('_').filter(|part| !part.is_empty()) {
        let chars: Vec<(usize, char)> = part.char_indices().collect();
        let mut begin = 0;
        for (at, &(index, ch)) in chars.iter().enumerate().skip(1) {
            let Some(&(_, previous)) = chars.get(at - 1) else {
                continue;
            };
            let next_lower = chars
                .get(at + 1)
                .is_some_and(|(_, next)| next.is_lowercase());
            // `readFile` splits before `F`; `HTTPSpawn` splits before `S`.
            let step = ch.is_uppercase()
                && (previous.is_lowercase()
                    || previous.is_ascii_digit()
                    || (previous.is_uppercase() && next_lower));
            if step {
                segments.extend(part.get(begin..index));
                begin = index;
            }
        }
        segments.extend(part.get(begin..));
    }
    segments
}

/// #14181: whether file line `line` sits inside a (possibly rustfmt-split)
/// inline const assertion block in `owner`'s body, whose first body line is
/// the owner's `start_line`. #15933: or inside a split `compile_error!`
/// invocation there.
fn in_owner_const_assertion(owner: &FunctionSummary, line: usize) -> bool {
    line.checked_sub(owner.start_line).is_some_and(|offset| {
        (owner.body.contains("const")
            && crate::analysis::probes::inline_const_assertion_lines(&owner.body)
                .contains(&(offset + 1)))
            || crate::analysis::probes::compile_error_lines(&owner.body).contains(&(offset + 1))
    })
}

pub(in crate::analysis) fn stop_reasons(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    related_tests: &[&TestSummary],
) -> Vec<StopReason> {
    let mut reasons = Vec::new();
    if owner_fn.is_none() {
        if is_compile_time_assertion(&probe.expression) {
            reasons.push(StopReason::CompileTimeInvariant);
        } else {
            reasons.push(StopReason::NoChangedRustLine);
        }
    } else if probe.family == ProbeFamily::StaticUnknown
        && (crate::analysis::probes::is_inline_const_assertion_line(&probe.expression)
            || crate::analysis::probes::is_compile_error_line(&probe.expression)
            || (probe.after.is_some()
                && owner_fn
                    .is_some_and(|owner| in_owner_const_assertion(owner, probe.location.line))))
    {
        // #14181: `const { assert!(N <= 249) };` inside a function is checked
        // when the function is built; a violating edit fails to compile. A
        // rustfmt-split block is found by its line in the owner's body. Only
        // an added-side probe sits on its own new-file line; a removed one's
        // location is where the deletion sits.
        reasons.push(StopReason::CompileTimeInvariant);
    }
    if is_unsafe_obligation(probe) {
        reasons.push(StopReason::UnsafeObligation);
    }
    if related_tests
        .iter()
        .any(|test| AssertKind::matches_in_test_body(&test.body))
    {
        reasons.push(StopReason::FixtureOpaque);
    }
    if AssertKind::matches_in_expression(&probe.expression) {
        reasons.push(StopReason::AsyncBoundaryOpaque);
    }
    if contains_macro_invocation(&probe.expression) {
        reasons.push(StopReason::ProcMacroOpaque);
    }
    reasons.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    reasons.dedup_by(|a, b| a.as_str() == b.as_str());
    reasons
}

fn contains_macro_invocation(expression: &str) -> bool {
    for (idx, ch) in expression.char_indices() {
        if ch != '!' || expression[idx + 1..].starts_with('=') {
            continue;
        }
        let before_bang = expression[..idx].trim_end();
        if before_bang
            .chars()
            .last()
            .is_some_and(|ch| ch == '_' || ch == ')' || crate::analysis::is_name_letter(ch))
        {
            return true;
        }
    }
    false
}

/// #3700: the typed next step for a wrapper error seam. It names what static
/// analysis cannot establish instead of prescribing an assertion the suite may
/// already contain.
pub(in crate::analysis) const WRAPPER_ERROR_BINDING_NEXT_STEP: &str = "Typed static limitation (wrapper_error_binding_unresolved): ripr cannot statically establish which error variant this error conversion carries, so an existing exact downcast witness is not statically creditable. Verify via real mutation testing or deeper conversion modeling.";

pub(in crate::analysis) fn recommended_next_step(
    probe: &Probe,
    class: &ExposureClass,
    owner_assertion_shaped: bool,
    stop_reasons: &[StopReason],
) -> Option<String> {
    recommended_next_step_with_boundary(
        probe,
        class,
        owner_assertion_shaped,
        stop_reasons,
        false,
        false,
    )
}

/// Next-step guidance when the caller knows whether a related test already
/// supplies the changed boundary input (infection `yes`, #10622). For a weak
/// predicate that means the input exists and only the oracle is weak, so the
/// "add boundary tests" template would be misleading. Guidance only: repair
/// eligibility is decided elsewhere.
pub(in crate::analysis) fn recommended_next_step_with_boundary(
    probe: &Probe,
    class: &ExposureClass,
    owner_assertion_shaped: bool,
    stop_reasons: &[StopReason],
    boundary_input_observed: bool,
    collection_contents_check_side_effect: bool,
) -> Option<String> {
    if boundary_input_observed
        && !owner_assertion_shaped
        && *class == ExposureClass::WeaklyExposed
        && matches!(probe.family, ProbeFamily::Predicate)
    {
        return Some(crate::domain::BOUNDARY_OBSERVED_WEAK_ORACLE_NEXT_STEP.to_string());
    }
    // RIPR-SPEC-0133: an assertion-shaped owner is the oracle, not the code
    // under test, so the standard code-under-test advice is incoherent for it.
    // The exposure class is unchanged; only the guidance is reframed.
    if owner_assertion_shaped {
        return assertion_shaped_next_step(probe, class, stop_reasons);
    }
    match class {
        ExposureClass::Exposed => None,
        ExposureClass::WeaklyExposed => Some(
            if matches!(
                probe.family,
                ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
            ) && wrapper_error_seam_expression(&[probe.expression.as_str()])
            {
                // #3700 (final consolidation): do not prescribe an assertion
                // the suite may already contain. The typed limitation names
                // what static analysis cannot establish; discriminating this
                // seam needs real mutation testing or deeper conversion
                // modeling (Into/From through Box).
                WRAPPER_ERROR_BINDING_NEXT_STEP
            } else if matches!(probe.family, ProbeFamily::ReturnValue)
                && super::exact_error_variant(&probe.expression).is_some()
            {
                // A changed `Err(...)` construction is not a "broad assertion"
                // gap: the related test may already assert an exact (sibling)
                // variant. The missing discriminator is an input that reaches
                // the changed error path plus an assertion pinning this exact
                // variant (RIPR-SPEC-0106).
                ERROR_RETURN_NEXT_STEP
            } else if matches!(probe.family, ProbeFamily::SideEffect)
                && collection_contents_check_side_effect
            {
                crate::analysis::repair_route::COLLECTION_CONTENTS_CHECK_NEXT_STEP
            } else if let Some(success) = super::owner_pin::unit_success::UnitSuccess::read(probe) {
                success.next_step()
            } else {
                weakly_exposed_guidance_for_family(&probe.family)
            }
            .to_string(),
        ),
        ExposureClass::ReachableUnrevealed => {
            if matches!(
                probe.family,
                ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
            ) && super::exact_error_variant(&probe.expression).is_some()
            {
                // A changed `Err(...)` construction with no observing
                // assertion: the actionable missing discriminator is the
                // exact variant (RIPR-SPEC-0106), not generic assertion
                // advice.
                Some("Add a test input that reaches the changed error path and assert the exact error variant it returns.".to_string())
            } else {
                Some("Add a meaningful assertion that observes the changed value, branch, error, field, event, or side effect.".to_string())
            }
        }
        ExposureClass::NoStaticPath => Some(crate::domain::NO_STATIC_PATH_NEXT_STEP.to_string()),
        ExposureClass::InfectionUnknown
        | ExposureClass::PropagationUnknown
        | ExposureClass::StaticUnknown => Some(uncertainty_next_step(
            class,
            stop_reasons,
            false,
            &probe.family,
        )),
    }
}

/// #7393: the family templates presume an assertion shape the related test
/// may not have — "instead of only is_err()" when no `is_err()` exists, or
/// "replace broad assertions" when the related test already is an
/// `assert_eq!`. When the strongest reach-establishing related oracle is
/// already exact, avoid presuming a broad assertion. Error-path advice names
/// the missing arm input; return-value advice first asks whether the change
/// can affect the return, since an exact effect assertion cannot establish it.
///
/// The caller annotates each row's miss reason first, so this selection
/// reads the same final rows the JSON/human projections render. A row is
/// eligible only when it establishes reach to the changed owner
/// ([`RelationReason::establishes_reach`]; a `SameTestFile` or
/// token-coincidence row never dictates the owner finding's advice) and its
/// annotated miss is not `missing_exact_assertion` (there the assertion
/// shape IS the gap). An observation-unconfirmed row stays eligible: the
/// suite's exact assertion exists, but it may observe a different sink. The oracle must also be
/// admitted as strong: a syntactic `assert_eq!` the classifier downgraded
/// (for example a self-computed expected value) does not establish an
/// independent exact discriminator, so "keep the exact assertion" would be
/// wrong advice for it.
///
/// Returns None when the strongest eligible related oracle is not an
/// admitted strong exact one (the family template stands), when no eligible
/// row exists, or for families whose templates already name the gap.
/// Wrapper-error seams and changed `Err(...)` constructions keep their
/// dedicated guidance at the caller.
pub(in crate::analysis) fn exact_oracle_gap_next_step(
    probe: &Probe,
    class: &ExposureClass,
    related: &[RelatedTest],
    missing: &[MissingDiscriminatorFact],
    owner_is_function: bool,
) -> Option<String> {
    if *class != ExposureClass::WeaklyExposed || related.is_empty() {
        return None;
    }
    let candidates = related.iter().filter(|test| {
        test.is_contributing()
            && test
                .relation_reason
                .is_none_or(|reason| reason.establishes_reach(owner_is_function))
            && test.miss != Some(RelatedTestMiss::MissingExactAssertion)
    });
    let strongest = candidates.max_by_key(|test| test.oracle_strength.rank())?;
    // An exact-kind oracle admitted as strong pins an independent expected
    // output; anything weaker (a broad error check, a smoke assertion, an
    // unreadable shape, or an exact-looking assertion the classifier
    // downgraded, such as a self-computed expected value) keeps the family
    // template, which is honest advice for those shapes.
    if !matches!(strongest.oracle_strength, OracleStrength::Strong) {
        return None;
    }
    if !matches!(
        strongest.oracle_kind,
        OracleKind::ExactValue
            | OracleKind::ExactErrorVariant
            | OracleKind::WholeObjectEquality
            | OracleKind::Snapshot
    ) {
        return None;
    }
    // #13037 review: `assert_eq!(b.0, b.0.clone())` compares a place with
    // a copy of itself, which ripr does not credit as a discriminator
    // (RIPR-SPEC-0094). Saying the gap "is not the assertion shape" would
    // then contradict the row; the family template stands.
    if strongest
        .oracle
        .as_deref()
        .is_some_and(super::reveal::compares_value_with_its_own_copy)
    {
        return None;
    }
    let family_gap = match probe.family {
        ProbeFamily::ErrorPath => {
            "Add a test input that executes the changed error arm and assert the exact variant or payload it produces"
        }
        ProbeFamily::ReturnValue => {
            "Check whether the change can affect the returned value. If it can, add a separating input and assert the exact returned value. If it cannot, test the changed effect separately; another input cannot distinguish unchanged returns"
        }
        // #13037: these families fall to "Strengthen the related assertion",
        // which nobody can follow once the assertion is already exact. What
        // is unestablished is the link from that assertion to this change.
        ProbeFamily::CallDeletion => {
            "Check whether the value that test asserts depends on the changed call. If it does, the assertion may already notice this change, which ripr could not confirm from the source. If it does not, assert the effect the call produces"
        }
        ProbeFamily::MatchArm => {
            "Check whether the value that test asserts comes from the changed arm. If it does, the assertion may already notice this change, which ripr could not confirm from the source. If an input selects the arm but its result is replaced before the assertion, assert that result where it is still observable or test the arm separately. If no related input selects the arm, add one and assert the exact value the arm produces"
        }
        ProbeFamily::FieldConstruction => {
            "Check whether the value that test asserts includes the changed field. If it does, the assertion may already notice this change, which ripr could not confirm from the source. If it does not, assert that field's exact value"
        }
        _ => return None,
    };
    let missing_value = missing
        .first()
        .map(|fact| format!(" Missing discriminator: `{}`.", fact.value))
        .unwrap_or_default();
    let oracle_context = if probe.family == ProbeFamily::ReturnValue {
        "already has an exact assertion; this does not establish observation of the returned value"
    } else {
        "already asserts an exact value; the gap is not the assertion shape"
    };
    Some(format!(
        "The related test `{}` {oracle_context}. {family_gap}.{missing_value}",
        strongest.name,
    ))
}

/// #15274: guidance for a `weakly_exposed` changed `Err(Type::Variant ..)`
/// when a related test already asserts exactly that value on a direct call of
/// the owner. The error-path template then asks for the assertion the test
/// already makes. What ripr did not establish is that the changed exit, not
/// another exit of the owner, returned the value at the test's input, and the
/// test itself settles that when it runs without this one line's change: the
/// rest of the diff may hold another guard that returns the same error, or the
/// variant itself. Wording only: the class and the row's strength are
/// unchanged.
///
/// The value must match as written, and it must mean the same in both places:
/// an expected value that only shares the variant, or a payload that reads a
/// binding, a constant or a call, keeps the template.
pub(in crate::analysis) fn asserted_error_next_step(
    probe: &Probe,
    class: &ExposureClass,
    related: &[RelatedTest],
    owner: &FunctionSummary,
    asserted_call_is_owner: &dyn Fn(&RelatedTest, &[String]) -> bool,
) -> Option<String> {
    if *class != ExposureClass::WeaklyExposed
        || !matches!(
            probe.family,
            ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
        )
    {
        return None;
    }
    super::exact_error_variant(&probe.expression)?;
    let changed = probe.expression.trim().trim_end_matches(';').trim_end();
    let changed = changed.strip_prefix("return ").unwrap_or(changed).trim();
    if !reads_the_same_everywhere(changed) {
        return None;
    }
    let value = written_value(changed)?;
    let test = related.iter().find(|test| {
        test.is_contributing()
            && test.oracle_strength == OracleStrength::Strong
            && test
                .relation_reason
                .is_some_and(|reason| reason.establishes_reach(true))
            && test
                .oracle
                .as_deref()
                .and_then(|oracle| asserted_owner_call(oracle, &owner.name, &value))
                .is_some_and(|qualifier| asserted_call_is_owner(test, &qualifier))
    })?;
    Some(format!(
        "The related test `{}` already asserts an exact value, `{}`, which this line returns, but ripr could not confirm that this line, not another path through `{}`, returned it there. Undo only this line's change and run that test: if its assertion fails, the test already covers this line. If it still passes, look for an input whose result changes when you undo it, and assert that result.",
        test.name, value, owner.name,
    ))
}

/// `text` as it is compared and shown: on one line, up to spacing. Spacing
/// inside a string or char literal is part of the value, so text holding one
/// is kept as written, and is not read when it spans lines.
fn written_value(text: &str) -> Option<String> {
    let text = text.trim();
    if text.contains(['"', '\'']) {
        return (!text.contains('\n')).then(|| text.to_string());
    }
    Some(super::one_line_call_text(text))
}

const PRIMITIVE_INTEGER_TYPES: [&str; 12] = [
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
];

/// Whether the constructed `value` means the same in the owner and in a test:
/// it holds only literals, type and variant paths, struct field names, and the
/// conversions that turn a literal into an owned one. A binding (`n`), a bare
/// constant (`LIMIT`, `N`, `lim::MAX`) or any other call may differ under one spelling.
fn reads_the_same_everywhere(value: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(value);
    let mut rest = masked.as_str();
    let mut before = "";
    while let Some(start) = rest.find(|ch: char| ch == '_' || ch.is_alphanumeric()) {
        let gap = rest[..start].trim();
        rest = &rest[start..];
        let end = rest
            .find(|ch: char| !(ch == '_' || ch.is_alphanumeric()))
            .unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        let settled = after.trim_start().starts_with(':')
            || word.starts_with(|ch: char| ch.is_ascii_digit())
            || matches!(word, "Err" | "Ok" | "Some" | "None" | "true" | "false")
            // `lim::MAX` may name another module in the test; a name after a
            // type (`E::Invalid`, `u32::MAX`) is that type's own.
            || (gap == "::"
                && word.starts_with(|ch: char| ch.is_ascii_uppercase())
                && (before.starts_with(|ch: char| ch.is_ascii_uppercase())
                    || PRIMITIVE_INTEGER_TYPES.contains(&before)))
            || (gap == "::" && before == "String" && word == "from")
            || (gap.ends_with('.') && matches!(word, "to_string" | "to_owned" | "into"));
        if !settled {
            return false;
        }
        before = word;
        rest = after;
    }
    true
}

/// The path qualifier of the owner call when `text` is
/// `assert_eq!(owner(..), expected)`, in either order and with an optional
/// message, and `expected` reads as `value` (see [`written_value`]). A
/// method call is not read, since its receiver may be another type.
fn asserted_owner_call(text: &str, owner: &str, value: &str) -> Option<Vec<String>> {
    let text = text.trim().trim_end_matches(';').trim_end();
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let start = "assert_eq!(".len();
    let arguments = masked.strip_prefix("assert_eq!(")?.strip_suffix(')')?;
    let first = top_level_comma(arguments)?;
    let rest = &arguments[first + 1..];
    let second = first + 1 + top_level_comma(rest).unwrap_or(rest.len());
    let left = start..start + first;
    let right = start + first + 1..start + second;
    // Literals are compared as written, so the raw text is read here.
    let expects = |span: &std::ops::Range<usize>| {
        text.get(span.clone())
            .and_then(written_value)
            .is_some_and(|operand| operand == value)
    };
    let call = |span: &std::ops::Range<usize>| whole_path_call(&masked[span.clone()], owner);
    match (expects(&left), expects(&right)) {
        (false, true) => call(&left),
        (true, false) => call(&right),
        _ => None,
    }
}

/// The path segments before `owner` when the masked `operand` is exactly one
/// call of `owner` through an optional plain path.
fn whole_path_call(operand: &str, owner: &str) -> Option<Vec<String>> {
    let operand = operand.trim();
    let open = operand.find('(')?;
    let mut segments: Vec<String> = operand[..open]
        .trim_end()
        .split("::")
        .map(|segment| segment.trim().to_string())
        .collect();
    let readable = segments.pop().as_deref() == Some(owner)
        && segments.iter().all(|segment| {
            !segment.is_empty()
                && segment
                    .chars()
                    .all(|ch| ch == '_' || crate::analysis::name_letter::is_settled_name_letter(ch))
        })
        // The call's own parenthesis closes the operand, so
        // `owner(a) && other` or `owner(a).not()` is not this shape.
        && matching_close(operand, open) == Some(operand.len() - 1);
    readable.then_some(segments)
}

/// #13037 review: guidance for a `weakly_exposed` finding whose strongest
/// contributing rows all compare a value with its own copy
/// (`assert_eq!(b.0, b.0.clone())`). The family template ("strengthen the
/// related assertion") presumes a shape gap the assertion does not have, and a
/// NaN payload can make such an assertion fail (#16227), so name what static
/// analysis did not establish and the two ways to settle it. Wording only: the
/// class and the row's strength are unchanged. `None` when any equally strong
/// contributing row is something else, so a mixed set keeps the template.
///
/// The step defers to the dedicated guidance (RIPR-SPEC-0259): an
/// assertion-shaped owner, a wrapper-error seam and a changed exact error
/// variant keep their own step. It also needs every matched row listed
/// (`matched_total` is the count before the render cap), since a dropped row
/// could be an equally strong independent check.
pub(in crate::analysis) fn self_comparison_next_step(
    probe: &Probe,
    class: &ExposureClass,
    related: &[RelatedTest],
    owner_is_function: bool,
    owner_assertion_shaped: bool,
    matched_total: usize,
) -> Option<String> {
    if *class != ExposureClass::WeaklyExposed
        || owner_assertion_shaped
        || super::wrapper_error_seam_expression(&[probe.expression.as_str()])
        || super::exact_error_variant(&probe.expression).is_some()
        || related.len() < matched_total
    {
        return None;
    }
    let candidates: Vec<&RelatedTest> = related
        .iter()
        .filter(|test| {
            test.is_contributing()
                && test.oracle.is_some()
                && test
                    .relation_reason
                    .is_none_or(|reason| reason.establishes_reach(owner_is_function))
        })
        .collect();
    let top = candidates
        .iter()
        .map(|test| test.oracle_strength.rank())
        .max()?;
    let strongest: Vec<&&RelatedTest> = candidates
        .iter()
        .filter(|test| test.oracle_strength.rank() == top)
        .collect();
    let all_self = strongest.iter().all(|test| {
        test.oracle
            .as_deref()
            .is_some_and(super::reveal::compares_value_with_its_own_copy)
    });
    if !all_self {
        return None;
    }
    let first = strongest.first()?;
    Some(format!(
        "The related test `{}` compares a value with its own copy; static analysis did not establish that this discriminates the changed behavior. Verify the changed behavior with the project's configured test runner (`cargo test` for ordinary Cargo tests), or assert against an independent expected value.",
        first.name
    ))
}

/// Guidance for an assertion-shaped owner, phrased for oracles rather than for
/// code under test. Unknowns name an inspection, not an established test gap.
fn assertion_shaped_next_step(
    probe: &Probe,
    class: &ExposureClass,
    stop_reasons: &[StopReason],
) -> Option<String> {
    match class {
        ExposureClass::Exposed => None,
        ExposureClass::WeaklyExposed => {
            Some(crate::domain::ASSERTION_SHAPED_WEAKLY_EXPOSED_NEXT_STEP.to_string())
        }
        ExposureClass::ReachableUnrevealed => {
            Some(crate::domain::ASSERTION_SHAPED_REACHABLE_UNREVEALED_NEXT_STEP.to_string())
        }
        ExposureClass::NoStaticPath => {
            Some(crate::domain::ASSERTION_SHAPED_NO_STATIC_PATH_NEXT_STEP.to_string())
        }
        ExposureClass::InfectionUnknown
        | ExposureClass::PropagationUnknown
        | ExposureClass::StaticUnknown => Some(uncertainty_next_step(
            class,
            stop_reasons,
            true,
            &probe.family,
        )),
    }
}

/// #9244 item 5: the inspection a developer performs for an `infection_unknown`
/// finding. Only a predicate has "sides of a condition"; other families name
/// what the changed expression produces (a scalar return value, an error
/// variant) or which arm an input selects, so the wording never asks for the
/// "other side" of a comparison that is not there.
fn infection_unknown_inspection_step(family: &ProbeFamily) -> &'static str {
    match family {
        ProbeFamily::Predicate => {
            "Open the related test, check whether it reaches the changed code, and inspect other existing tests. Trace their inputs through the local or computed operand (including default and empty cases) to see which side of the changed condition they exercise, then name an input that would exercise the other side. ripr.toml does not support fixture/builder value mappings."
        }
        ProbeFamily::MatchArm => {
            "Open the related test, check whether it reaches the changed code, and inspect other existing tests. Trace their inputs through the local or computed operand (including default and empty cases) to see which match arm each input selects, then name an input that would select the changed arm. ripr.toml does not support fixture/builder value mappings."
        }
        ProbeFamily::CallDeletion | ProbeFamily::SideEffect => {
            "Open the related test, check whether it reaches the changed code, and inspect other existing tests. Trace their inputs through the local or computed operand (including default and empty cases) to see whether the call runs and what it does or changes that a test could observe, then name an input for which that observable effect would differ between the original and changed code. ripr.toml does not support fixture/builder value mappings."
        }
        ProbeFamily::ReturnValue
        | ProbeFamily::ErrorPath
        | ProbeFamily::FieldConstruction
        | ProbeFamily::StaticUnknown => {
            "Open the related test, check whether it reaches the changed code, and inspect other existing tests. Trace their inputs through the local or computed operand (including default and empty cases) to see what the changed expression produces for each, then name an input for which the original and changed code would produce different results. ripr.toml does not support fixture/builder value mappings."
        }
    }
}

/// The same uncertainty-resolution action feeds every Finding consumer. No
/// new evidence or classification is inferred from a suggested experiment.
fn uncertainty_next_step(
    class: &ExposureClass,
    reasons: &[StopReason],
    assertion_shaped: bool,
    family: &ProbeFamily,
) -> String {
    let mut step = if assertion_shaped {
        crate::domain::ASSERTION_SHAPED_INFECTION_UNKNOWN_NEXT_STEP.to_string()
    } else {
        match class {
            ExposureClass::InfectionUnknown => infection_unknown_inspection_step(family),
            ExposureClass::PropagationUnknown => "Trace the changed value to its output or effect, and inspect what the related test actually checks. If it has an assertion, inspect exactly what that assertion observes.",
            _ => "Inspect the changed behavior and its existing tests; ripr has not established a test gap.",
        }.to_string()
    };
    let mut added = Vec::new();
    for reason in reasons {
        let action = match reason {
            StopReason::NoChangedRustLine => {
                "Inspect the changed declaration and the behavior that consumes it; ripr could not place this line inside an analyzed Rust function."
            }
            StopReason::ProcMacroOpaque | StopReason::MacroReachUnresolved => {
                "Inspect the macro invocation and the output or effect it produces; ripr does not expand the macro."
            }
            StopReason::FixtureOpaque => {
                "A related test mentions a fixture, builder, or generator; inspect its produced input before deciding another case is needed."
            }
            StopReason::AsyncBoundaryOpaque => {
                "If a task boundary is involved, check whether related tests wait for completion and what resulting effects they check."
            }
            StopReason::FeatureUnknown => {
                "Check the intended Cargo feature/cfg settings and whether any relevant gated tests or assertions actually run."
            }
            StopReason::DynamicDispatchUnresolved => {
                "Identify the receiver and implementation the existing test uses at the unresolved call."
            }
            StopReason::ExternalCrateBoundary => {
                "Inspect the observable contract at the external-crate boundary; ripr does not follow that path."
            }
            StopReason::MaxDepthReached | StopReason::TransitiveReachUnresolved => {
                "Inspect the helper call chain to the changed owner before adding a direct test merely to satisfy static analysis."
            }
            StopReason::HelperIdentityUnresolved => {
                "Identify which same-named helper the existing test calls before changing any test."
            }
            StopReason::CompileTimeInvariant => {
                "Check the assertion by building with the target, features and cfg that include it (a gated assertion is not compiled otherwise); a violating edit fails to compile, so no test observes it."
            }
            StopReason::UnsafeObligation => {
                "Review the safety contract and each caller or assumption site by hand; a safe-code test cannot discharge an unsafe obligation."
            }
            StopReason::GapEvidenceUnresolved => {
                "Inspect the refused assertion and whether it runs; an unreadable assertion is not an established missing test."
            }
            StopReason::InfectionEvidenceUnknown
            | StopReason::PropagationEvidenceUnknown
            | StopReason::StaticProbeUnknown => continue,
        };
        if !added.contains(&action) {
            step.push(' ');
            step.push_str(action);
            added.push(action);
        }
    }
    step.push_str(" Add or tighten a test only if this finds a gap; compare old and new code with the project's configured test runner (`cargo test` for ordinary Cargo tests). The static class may remain unknown.");
    step
}

/// #15149: for an owner that declares `-> bool`, `assert!(owner(..))` is
/// `assert_eq!(owner(..), true)` and `assert!(!owner(..))` is
/// `assert_eq!(owner(..), false)`: each already checks the exact result. The
/// return-value template ("replace broad assertions with exact equality")
/// then names a rewrite that checks the same values, which cannot tell the
/// old code from the new on the inputs already tested. What is missing is an
/// input on which the two versions return different booleans.
///
/// Fires only for a weakly exposed return-value probe of a `-> bool` owner
/// when every contributing row that establishes reach to the owner asserts
/// the owner call's result directly in one of those two forms. Any other row
/// (a broad or unreadable oracle, a method receiver, a turbofish, a bound
/// result) keeps the family template. Guidance only: the exposure class,
/// stages and repair eligibility are decided elsewhere and are unchanged.
pub(in crate::analysis) fn bool_owner_exact_result_next_step(
    probe: &Probe,
    class: &ExposureClass,
    owner: Option<&FunctionSummary>,
    related: &[RelatedTest],
    asserted_call_is_owner: &dyn Fn(&RelatedTest, &[String]) -> bool,
) -> Option<String> {
    if *class != ExposureClass::WeaklyExposed || probe.family != ProbeFamily::ReturnValue {
        return None;
    }
    let owner = owner?;
    if super::owner_pin::declared_return_type(&owner.body).as_deref() != Some("bool") {
        return None;
    }
    let mut reaching = related
        .iter()
        .filter(|test| {
            test.is_contributing()
                && test
                    .relation_reason
                    .is_none_or(|reason| reason.establishes_reach(true))
        })
        .peekable();
    reaching.peek()?;
    // A row annotated `missing_exact_assertion` says the assertion shape IS
    // the gap (the same exclusion `exact_oracle_gap_next_step` makes), so it
    // keeps the family template here rather than being read as exact.
    // The row's relation reason is test-level reach: the test calls the
    // owner somewhere, not necessarily in this assertion. A same-named rival
    // asserted beside an unasserted owner call must not borrow the owner's
    // step, so the asserted call itself must settle on the owner (#15537
    // review); anything unsettled keeps the family template.
    if !reaching.all(|test| {
        test.miss != Some(RelatedTestMiss::MissingExactAssertion)
            && test
                .oracle
                .as_deref()
                .and_then(|oracle| asserted_bool_owner_call(oracle, &owner.name))
                .is_some_and(|qualifier| asserted_call_is_owner(test, &qualifier))
    }) {
        return None;
    }
    Some(format!(
        "The related tests already assert the exact boolean result of `{}`, so rewriting them with exact equality would check the same values. Add a test with an input whose boolean result differs between the old and new code, and assert that result.",
        owner.name
    ))
}

/// Whether `text` is `assert!(owner(..))` or `assert!(!owner(..))` (plain,
/// `std::` or `core::` rooted, with optional message arguments), where the
/// condition is exactly one call of `owner` through an optional plain path.
/// Returns the call's module-path qualifier in source order (empty for a
/// bare call), or `None` for any other shape. The text match is by the
/// path's last segment only; which definition the qualified call names is
/// the caller's `asserted_call_is_owner` question.
fn asserted_bool_owner_call(text: &str, owner: &str) -> Option<Vec<String>> {
    let text = text.trim().trim_end_matches(';').trim_end();
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    if masked.len() != text.len() {
        return None;
    }
    let bang = masked.find("assert!")?;
    if !matches!(
        masked[..bang].trim(),
        "" | "std::" | "core::" | "::std::" | "::core::"
    ) {
        return None;
    }
    let open = masked[bang..].find('(')? + bang;
    if !masked[bang + "assert!".len()..open].trim().is_empty()
        || matching_close(&masked, open) != Some(masked.len() - 1)
    {
        return None;
    }
    let inner = &masked[open + 1..masked.len() - 1];
    let condition = inner[..top_level_comma(inner).unwrap_or(inner.len())].trim();
    let condition = condition
        .strip_prefix('!')
        .map_or(condition, str::trim_start);
    whole_path_call(condition, owner)
}

/// The offset of the bracket closing the one at `open` in `text`.
fn matching_close(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in text.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// The offset of the first comma outside every bracket in `text`.
fn top_level_comma(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in text.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => return Some(offset),
            _ => {}
        }
    }
    None
}

const ERROR_PATH_NEXT_STEP: &str =
    "Assert the exact error variant or payload instead of only is_err().";

const ERROR_RETURN_NEXT_STEP: &str = "Add a test input that reaches the changed error path and assert the exact error variant it returns.";

/// #20742: fits the two changed-error templates to the listed related tests.
///
/// - A test that calls the owner and compares a whole error of the changed
///   variant (`assert_eq!(actual, Err(E::Bad(1)))`) has nothing sharper to
///   assert; ripr only failed to tie it to the changed line. The step names
///   that test and says how to settle it.
/// - The error-path template names an `is_err()` check. When no listed test has
///   one (it asserts only the variant with `matches!(..)`, or checks something
///   else), the step asks for the exact error without it.
pub(in crate::analysis) fn error_path_step_for_listed_tests(
    step: String,
    probe: &Probe,
    related: &[RelatedTest],
) -> String {
    if step != ERROR_PATH_NEXT_STEP && step != ERROR_RETURN_NEXT_STEP {
        return step;
    }
    if let Some(variant) = super::exact_error_variant(&probe.expression)
        && let Some(test) = related.iter().find(|test| {
            test.is_contributing()
                && test.miss == Some(RelatedTestMiss::ObservationUnconfirmed)
                && test.oracle_kind == OracleKind::ExactErrorVariant
                && test.oracle_strength == OracleStrength::Strong
                && test
                    .relation_reason
                    .is_some_and(|reason| reason.establishes_reach(true))
                && test
                    .oracle
                    .as_deref()
                    .is_some_and(|oracle| compares_whole_variant(oracle, &variant))
        })
    {
        return format!(
            "The related test `{}` already asserts an exact `{variant}` error, but ripr could not confirm that the changed line returned it there. Undo only this line's change and run that test: if its assertion fails, the test already covers this line. If it still passes, look for an input whose error changes when you undo it, and assert that error.",
            test.name,
        );
    }
    let checks_is_err = |test: &RelatedTest| {
        test.oracle
            .as_deref()
            .is_some_and(|oracle| oracle.contains("is_err"))
    };
    if step == ERROR_PATH_NEXT_STEP && !related.is_empty() && !related.iter().any(checks_is_err) {
        "Assert the exact error the change returns: its variant and any values it carries."
            .to_string()
    } else {
        step
    }
}

/// Whether `oracle` compares a whole error of the `variant` path, spelled by
/// its last two segments: with `assert_eq!`, or with a `matches!` pattern that
/// holds only literals after the variant, so no `..`, `_` or binding accepts
/// another payload.
fn compares_whole_variant(oracle: &str, variant: &str) -> bool {
    let mut segments = variant.rsplitn(3, "::");
    let last = segments.next().unwrap_or(variant);
    let spelled = match segments.next() {
        Some(owner) => format!("{owner}::{last}"),
        None => last.to_string(),
    };
    let equality = oracle.starts_with("assert_eq!");
    let masked = crate::analysis::extract::mask_comments_and_strings(oracle);
    let is_name = |ch: Option<char>| ch.is_some_and(|ch| ch.is_alphanumeric() || ch == '_');
    masked.match_indices(&spelled).any(|(at, _)| {
        let rest = &masked[at + spelled.len()..];
        !is_name(masked[..at].chars().next_back())
            && !is_name(rest.chars().next())
            && (equality
                || (oracle.starts_with("assert!(matches!(")
                    && !rest.contains("..")
                    && !rest.contains('|')
                    && reads_the_same_everywhere(rest)))
    })
}

fn weakly_exposed_guidance_for_family(family: &ProbeFamily) -> &'static str {
    match family {
        ProbeFamily::Predicate => {
            "Add boundary tests for below, equal, and above the changed threshold with exact assertions."
        }
        ProbeFamily::ErrorPath => ERROR_PATH_NEXT_STEP,
        ProbeFamily::SideEffect => {
            "Add a mock expectation, event receiver assertion, persisted-state check, or metric assertion for the changed effect."
        }
        ProbeFamily::ReturnValue => {
            "Replace broad assertions with exact equality or a property that constrains the changed returned value."
        }
        _ => "Strengthen the related assertion so it discriminates the changed behavior.",
    }
}

#[cfg(kani)]
mod kani_proofs;

#[cfg(test)]
mod tests;

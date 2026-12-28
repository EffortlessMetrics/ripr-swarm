//! TypeScript preview → complete repair-packet projection (RIPR-SPEC-0087 §PR7).
//!
//! This module implements the **projection** side of the
//! TypeScript-actionability gate: it reads evidence lines from a
//! `preview`-language finding and — when every precondition in §1.2 holds —
//! builds a `GapRecord` that can be fed to the **shared** Rust validator
//! `validate_agent_gap_record_packet` to determine `repair_packet_ready`.
//!
//! Architectural constraints (non-negotiable):
//! - The validator lives in `output::agent_seam_packets`; this module may call
//!   it because both modules are inside `output/`.
//! - Analysis modules (`analysis/**`) must NOT import `crate::output`, so the
//!   projection CANNOT live there.
//! - No parallel TypeScript-specific completeness validator is introduced.
//!   The only flip gate is `validate_agent_gap_record_packet(..) == Ok(())`.

use crate::domain::{Finding, OracleKind, OracleStrength, ProbeFamily, RelatedTest, StageState};
use crate::output::gap_decision_ledger::{
    GapAnchor, GapRecord, GapRepairRoute, ProjectionEligibility, preview_receipt_write_command,
};
use observed_value::{
    ObservedOwnerValue, holds_awaited_value, is_thunk, observed_owner_value, value_preserving_core,
};
use ripr_contract::domain::language_capability::{
    CapabilityFamily, cell_state, state_establishes_capability,
};
use std::collections::BTreeMap;

mod assertion_style;
mod local_call;
mod observed_value;

/// The authority-boundary string carried by all TypeScript preview packets.
const TS_AUTHORITY_BOUNDARY: &str = "preview_advisory_only";

/// The target assertion shape projected for a TypeScript repair packet,
/// together with the static reachability verdict that produced it (#4105).
///
/// A complete packet must not present the observed call input as the shape for
/// the missing discriminator when that input statically cannot reach the named
/// boundary: an agent following the packet verbatim would duplicate a
/// non-discriminating assertion while the packet claims "complete and
/// delegatable".
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum TargetAssertionShape {
    /// The observed oracle shape stands: an argument of the observed call has
    /// the boundary value, the discriminator is not a comparison that an input
    /// can be checked against, or the observed check is weak and an exact one
    /// of the same call is the repair.
    Observed { shape: String },
    /// The observed call input provably does NOT reach the named boundary.
    /// `shape` carries an explicit boundary placeholder instead of the
    /// observed input, and the packet must fail closed through the shared
    /// validator.
    Unreachable {
        shape: String,
        observed_call: String,
        discriminator: String,
    },
    /// The borrowed expression nests same-callee calls. Boundary evidence
    /// binds individual positions, not the validity of either call shape.
    UnverifiedNestedOwner {
        shape: String,
        discriminator: String,
    },
    /// The discriminator's boundary operand is a named constant
    /// (`amount == DISCOUNT_THRESHOLD`) that this projection cannot resolve
    /// to a concrete value, so no observed literal input can be shown to hit
    /// it (#4215). `shape` carries the same boundary placeholder as
    /// `Unreachable`, and the packet fails closed: "undecided" is not
    /// evidence that the observed input discriminates the boundary.
    UnresolvedBoundary {
        shape: String,
        observed_call: String,
        discriminator: String,
        constant: String,
    },
    /// The discriminator's boundary operand is a plain identifier
    /// (`amount == threshold`) that the observed call is not shown to bind to
    /// a concrete value (#4759): either the analysis side did not pin both
    /// sides as read-only owner parameters, or the observed arguments at
    /// those positions are not both integer literals. Also a compared
    /// parameter whose value the observed call does not show (`free(n)`,
    /// `free(3, 4)`; #22231). `shape` carries the boundary placeholder and the
    /// packet fails closed.
    UnboundOperand {
        shape: String,
        observed_call: String,
        discriminator: String,
        operand: String,
    },
    /// The observed call input does not hit the boundary (or its constant
    /// was unresolved on the discriminator text alone), but the analysis
    /// side pinned the boundary input statically (`typescript_boundary_input`
    /// evidence: the owner reads the parameter unchanged and the other operand
    /// is an integer literal or a single immutable integer module `const`).
    /// `shape` is the observed call with that argument replaced by the
    /// boundary value, so the packet stays delegatable with a concrete input
    /// that hits the missing discriminator.
    DerivedBoundary {
        shape: String,
        observed_call: String,
        boundary_call: String,
        discriminator: String,
        operand: String,
        value: i64,
    },
    /// The discriminator is a `typeof` kind test (`typeof input == "function"`,
    /// #11196): the missing assertion calls the owner with a value OF that
    /// kind. The observed input is never reused (a repeat of it is the call
    /// the finding is weak on), and the kind's name as a string is not a value
    /// of the kind it names. `shape` states the kind with an example in place
    /// of the argument, and the packet stays delegatable.
    KindInput {
        shape: String,
        observed_call: String,
        discriminator: String,
        kind: String,
    },
    /// The observed value is not the owner call's own value (#16502): it
    /// reads a member of the result, formats it, combines two owner calls,
    /// or holds a comment beside a `/` that cannot be told apart from it.
    /// No concrete shape is built from it. `shape` names the owner call with
    /// a placeholder input, and the packet fails closed.
    NotWholeOwnerCall { shape: String, owner: String },
    /// The related test already checks the result of the observed call, which
    /// is not shown to tell the two versions apart (#22231): the missing check
    /// names a result (`return value == n * 3`), or the boundary value stands
    /// where another parameter may take it. `shape` asks for another input,
    /// and the packet fails closed.
    RepeatedCheck {
        shape: String,
        observed_call: String,
        discriminator: String,
    },
}

/// The analysis-side boundary input fact (`typescript_boundary_input:
/// parameter=<p>;index=<i>;operand=<o>;value=<v>`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TypeScriptBoundaryInputFact {
    parameter: String,
    index: usize,
    operand: String,
    value: i64,
}

const TYPESCRIPT_BOUNDARY_INPUT_PREFIX: &str = "typescript_boundary_input: ";

impl TypeScriptBoundaryInputFact {
    /// Parse one evidence line; any missing or malformed field is `None`.
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let body = line.strip_prefix(TYPESCRIPT_BOUNDARY_INPUT_PREFIX)?;
        let mut fields = BTreeMap::new();
        for field in body.split(';') {
            let (key, value) = field.split_once('=')?;
            if fields.insert(key.trim(), value.trim()).is_some() {
                return None;
            }
        }
        if fields.len() != 4 {
            return None;
        }
        let parameter = fields.get("parameter")?.to_string();
        let operand = fields.get("operand")?.to_string();
        if !is_plain_identifier(&parameter) || operand.is_empty() {
            return None;
        }
        Some(Self {
            parameter,
            index: fields.get("index")?.parse().ok()?,
            operand,
            value: fields.get("value")?.parse().ok()?,
        })
    }
}

/// The single boundary input fact on a finding; two or more disagreeing
/// lines are ambiguous and yield `None`.
fn typescript_boundary_input_fact(finding: &Finding) -> Option<TypeScriptBoundaryInputFact> {
    single_evidence_line(finding, TYPESCRIPT_BOUNDARY_INPUT_PREFIX)
        .and_then(TypeScriptBoundaryInputFact::parse)
}

/// The analysis-side fact that both sides of the changed comparison are
/// read-only owner parameters (`typescript_boundary_parameters:
/// parameter=<p>;index=<i>;operand=<o>;operand_index=<j>`, #4759).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TypeScriptBoundaryParametersFact {
    parameter: String,
    index: usize,
    operand: String,
    operand_index: usize,
}

const TYPESCRIPT_BOUNDARY_PARAMETERS_PREFIX: &str = "typescript_boundary_parameters: ";

impl TypeScriptBoundaryParametersFact {
    /// Parse one evidence line; any missing, duplicate, or malformed field,
    /// or two sides naming the same parameter or position, is `None`.
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let body = line.strip_prefix(TYPESCRIPT_BOUNDARY_PARAMETERS_PREFIX)?;
        let mut fields = BTreeMap::new();
        for field in body.split(';') {
            let (key, value) = field.split_once('=')?;
            if fields.insert(key.trim(), value.trim()).is_some() {
                return None;
            }
        }
        if fields.len() != 4 {
            return None;
        }
        let parameter = fields.get("parameter")?.to_string();
        let operand = fields.get("operand")?.to_string();
        let index: usize = fields.get("index")?.parse().ok()?;
        let operand_index: usize = fields.get("operand_index")?.parse().ok()?;
        if !is_plain_identifier(&parameter)
            || !is_plain_identifier(&operand)
            || parameter == operand
            || index == operand_index
        {
            return None;
        }
        Some(Self {
            parameter,
            index,
            operand,
            operand_index,
        })
    }

    /// The argument positions of `(receiver, boundary)` when the fact names
    /// exactly these two parameters, in either order.
    fn positions_for(&self, receiver: &str, boundary: &str) -> Option<(usize, usize)> {
        if receiver == self.parameter && boundary == self.operand {
            Some((self.index, self.operand_index))
        } else if receiver == self.operand && boundary == self.parameter {
            Some((self.operand_index, self.index))
        } else {
            None
        }
    }
}

/// The analysis-side fact that a keyword took the place of a literal that a
/// read-only owner parameter is strictly compared with
/// (`typescript_boundary_keyword: parameter=<p>;index=<i>;operand=null;replaced="a"`,
/// #21888), as `(index, [operand, replaced])`.
fn typescript_boundary_keyword_fact(finding: &Finding) -> Option<(usize, [&str; 2])> {
    let line = single_evidence_line(finding, "typescript_boundary_keyword: ")?;
    // The replaced text comes last because it may hold a `;`.
    let mut fields = line.split_once(": ")?.1.splitn(4, ';');
    fields.next()?.strip_prefix("parameter=")?;
    let index = fields.next()?.strip_prefix("index=")?.parse().ok()?;
    let keyword = fields.next()?.strip_prefix("operand=")?;
    let replaced = fields.next()?.strip_prefix("replaced=")?;
    Some((index, [keyword, replaced]))
}

fn typescript_boundary_parameters_fact(
    finding: &Finding,
) -> Option<TypeScriptBoundaryParametersFact> {
    single_evidence_line(finding, TYPESCRIPT_BOUNDARY_PARAMETERS_PREFIX)
        .and_then(TypeScriptBoundaryParametersFact::parse)
}

/// #20481: for an edit of `==` to `===`, a complete packet would repeat
/// `isBlank("a")` where the missing check is `value == undefined`, a call that
/// both versions answer alike. Even a call that passes `undefined` may leave
/// before the comparison, so no observed call is repeated for such an edit.
fn refuse_repeat_for_strictness_edit(
    finding: &Finding,
    shape: TargetAssertionShape,
    observed: &str,
    missing_discriminator: Option<&str>,
    callable: Option<&str>,
) -> TargetAssertionShape {
    let (Some(_), Some(discriminator), Some(callable)) = (
        evidence_value(finding, "typescript_boundary_strictness: "),
        missing_discriminator,
        callable,
    ) else {
        return shape;
    };
    if shape.packet_ineligibility_reason().is_some() {
        return shape;
    }
    TargetAssertionShape::Unreachable {
        shape: format!(
            "expect({callable}(/* boundary input for {discriminator} */)).toBe(expected)"
        ),
        observed_call: observed.to_string(),
        discriminator: discriminator.to_string(),
    }
}

/// #20482: the owner computes the compared value itself, so a call argument
/// that equals the boundary literal is not shown to hit it. A shape that would
/// be ready becomes an unbound operand; a shape already refused keeps its own
/// reason.
fn refuse_boundary_on_local(
    finding: &Finding,
    shape: TargetAssertionShape,
    observed: &str,
    missing_discriminator: Option<&str>,
    callable: Option<&str>,
) -> TargetAssertionShape {
    let Some(local) = evidence_value(finding, "typescript_boundary_local: ") else {
        return shape;
    };
    let (Some(discriminator), Some(callable)) = (missing_discriminator, callable) else {
        return shape;
    };
    if shape.packet_ineligibility_reason().is_some() {
        return shape;
    }
    TargetAssertionShape::UnboundOperand {
        shape: format!(
            "expect({callable}(/* boundary input for {discriminator} */)).toBe(expected)"
        ),
        observed_call: observed.to_string(),
        discriminator: discriminator.to_string(),
        operand: local.to_string(),
    }
}

/// The only evidence line with `prefix`; none or several is `None`.
fn single_evidence_line<'f>(finding: &'f Finding, prefix: &str) -> Option<&'f str> {
    let mut lines = finding
        .evidence
        .iter()
        .filter(|line| line.starts_with(prefix));
    let first = lines.next()?;
    if lines.next().is_some() {
        return None;
    }
    Some(first)
}

fn typescript_owner_name(finding: &Finding) -> Option<&str> {
    finding
        .probe
        .owner
        .as_ref()
        .and_then(|sym| sym.0.rsplit("::").next())
        .or_else(|| evidence_value(finding, "owner: "))
}

fn repair_callable(finding: &Finding) -> Option<&str> {
    let mut aliases = finding
        .evidence
        .iter()
        .filter_map(|line| line.strip_prefix("typescript_repair_callable: "));
    let alias = aliases.next();
    if aliases.next().is_some() {
        return None;
    }
    alias.or_else(|| typescript_owner_name(finding))
}

/// The related-test row an oracle evidence ref points into: the last row of
/// that file starting at or before the referenced line.
fn proof_row<'a>(finding: &'a Finding, reference: &str) -> Option<&'a crate::domain::RelatedTest> {
    let (file, line) = reference.rsplit_once(':')?;
    let line = line.parse::<usize>().ok()?;
    let file = file.replace('\\', "/");
    finding
        .related_tests
        .iter()
        .filter(|row| row.file.to_string_lossy().replace('\\', "/") == file && row.line <= line)
        .max_by_key(|row| row.line)
}

/// True when `expression` names no identifier other than `callable` (and
/// the reserved literals `true`, `false`, `null`). Arguments copied from a sibling test's call are only
/// carried into another test when nothing in them could be a binding local
/// to the sibling.
fn names_only(expression: &str, callable: &str) -> bool {
    let mut chars = expression.chars().peekable();
    while let Some(ch) = chars.next() {
        if matches!(ch, '\'' | '"' | '`') {
            // Skip the literal; a template's `${...}` is refused below.
            let mut escaped = false;
            for inner in chars.by_ref() {
                if ch == '`' && inner == '$' && !escaped {
                    return false;
                }
                if escaped {
                    escaped = false;
                } else if inner == '\\' {
                    escaped = true;
                } else if inner == ch {
                    break;
                }
            }
        } else if ch.is_ascii_digit() {
            // A numeric literal with its suffix or exponent (`1e5`, `10n`).
            while chars
                .peek()
                .is_some_and(|next| next.is_alphanumeric() || matches!(next, '_' | '.'))
            {
                chars.next();
            }
        } else if ch.is_alphabetic() || matches!(ch, '_' | '$') {
            let mut word = String::from(ch);
            while let Some(next) = chars.peek().copied() {
                if !(next.is_alphanumeric() || matches!(next, '_' | '$')) {
                    break;
                }
                word.push(next);
                chars.next();
            }
            if word != callable
                // Only reserved literals: `undefined`, `NaN` and `Infinity`
                // are identifiers a test can rebind.
                && !matches!(word.as_str(), "true" | "false" | "null")
            {
                return false;
            }
        }
    }
    true
}

/// The proof is retained in persisted findings. Its callable and original
/// oracle are also the public owner (or alias) and oracle evidence fields.
pub(super) fn selected_call_witness(finding: &Finding) -> Option<&str> {
    let line = single_evidence_line(finding, "typescript_repair_witness: ")?;
    let (target, expression) = line
        .strip_prefix("typescript_repair_witness: ")?
        .split_once(" = ")?;
    (Some(target) == repair_callable(finding)
        && Some(expression) == single_evidence_value(finding, "typescript_oracle_observed: "))
    .then_some(line)
}

fn single_evidence_value<'f>(finding: &'f Finding, prefix: &str) -> Option<&'f str> {
    single_evidence_line(finding, prefix)?.strip_prefix(prefix)
}

impl TargetAssertionShape {
    fn shape(&self) -> &str {
        match self {
            Self::Observed { shape } => shape,
            Self::Unreachable { shape, .. }
            | Self::UnverifiedNestedOwner { shape, .. }
            | Self::UnresolvedBoundary { shape, .. }
            | Self::UnboundOperand { shape, .. }
            | Self::DerivedBoundary { shape, .. }
            | Self::KindInput { shape, .. }
            | Self::NotWholeOwnerCall { shape, .. }
            | Self::RepeatedCheck { shape, .. } => shape,
        }
    }

    /// Shared-validator ineligibility reason when the observed call input
    /// provably cannot reach the named boundary. `None` keeps the packet
    /// eligible through the normal complete-contract projection.
    fn packet_ineligibility_reason(&self) -> Option<String> {
        match self {
            Self::Observed { .. } | Self::DerivedBoundary { .. } | Self::KindInput { .. } => None,
            Self::UnverifiedNestedOwner { discriminator, .. } => Some(format!(
                "do not replay the nested call; find a direct owner call with matching arguments \
                 that reaches `{discriminator}`"
            )),
            Self::NotWholeOwnerCall { owner, .. } => Some(format!(
                "write an assertion on the whole `{owner}(...)` result before this repair can \
                 be handed to an agent: the related assertion does not assert that result \
                 itself, so its expression is not reused as the shape"
            )),
            Self::Unreachable {
                observed_call,
                discriminator,
                ..
            } => Some(format!(
                "derive an input that hits the boundary before this repair can be \
                 handed to an agent: observed call input `{observed_call}` does not \
                 reach the missing check `{discriminator}`"
            )),
            Self::UnresolvedBoundary {
                observed_call,
                discriminator,
                constant,
                ..
            } => Some(format!(
                "derive an input equal to `{constant}` before this repair can be \
                 handed to an agent: boundary constant `{constant}` in the missing \
                 discriminator `{discriminator}` is not resolved to a concrete value, \
                 so the observed call input `{observed_call}` is not shown to hit it"
            )),
            Self::UnboundOperand {
                observed_call,
                discriminator,
                operand,
                ..
            } => Some(format!(
                "derive an input where `{discriminator}` holds before this repair can \
                 be handed to an agent: boundary operand `{operand}` is not bound to a concrete \
                 value by the observed call input `{observed_call}`, so that input is \
                 not shown to hit it"
            )),
            Self::RepeatedCheck { observed_call, .. } => Some(format!(
                "derive an input on which the change shows before this repair can be handed \
                 to an agent: the related test already checks `{observed_call}`, and that call \
                 is not shown to tell the two versions apart"
            )),
        }
    }

    /// Stop condition forbidding reuse of the observed input when the packet
    /// fails closed on the boundary; `None` for the observed shape.
    fn boundary_stop_condition(&self) -> Option<String> {
        match self {
            Self::Observed { .. } => None,
            Self::DerivedBoundary {
                observed_call,
                boundary_call,
                discriminator,
                operand,
                value,
                ..
            } => {
                let source = if *operand == value.to_string() {
                    "the literal boundary".to_string()
                } else {
                    format!("`{operand}` = {value}")
                };
                Some(format!(
                    "The observed call `{observed_call}` is not shown to hit the missing \
                     discriminator `{discriminator}`; the boundary input `{boundary_call}` \
                     is derived from {source}. Stop if that derivation no longer holds: \
                     re-run `ripr check` before writing the assertion."
                ))
            }
            Self::KindInput {
                observed_call,
                discriminator,
                kind,
                ..
            } => Some(format!(
                "Do not reuse the observed call `{observed_call}` or pass the string \"{kind}\"; \
                 the missing discriminator `{discriminator}` is met by a value whose typeof is \
                 \"{kind}\", written as that value in the call (a type assertion is allowed, \
                 a variable is not). Pass it at the position of the parameter the guard reads."
            )),
            Self::UnverifiedNestedOwner { discriminator, .. } => Some(format!(
                "Do not replay the nested call; find a direct owner call with arguments that \
                 match its parameters and reach `{discriminator}`."
            )),
            Self::Unreachable { discriminator, .. } => Some(format!(
                "Do not reuse the observed call input; it cannot reach the missing \
                 discriminator `{discriminator}`. Derive an input that hits the \
                 boundary first."
            )),
            Self::UnresolvedBoundary {
                discriminator,
                constant,
                ..
            } => Some(format!(
                "Do not reuse the observed call input; it is not shown to equal \
                 `{constant}` in the missing discriminator `{discriminator}`. Derive \
                 an input equal to `{constant}` first."
            )),
            Self::UnboundOperand {
                discriminator,
                operand,
                ..
            } => Some(format!(
                "Do not reuse the observed call input; it is not shown to bind \
                 `{operand}` so that the missing discriminator `{discriminator}` \
                 holds. Derive an input where `{discriminator}` holds first."
            )),
            Self::NotWholeOwnerCall { owner, .. } => Some(format!(
                "Do not reuse the related assertion's expression; it is not the whole \
                 `{owner}(...)` result. Assert that result with an input that reaches the \
                 changed behavior."
            )),
            Self::RepeatedCheck {
                observed_call,
                discriminator,
                ..
            } => Some(format!(
                "Do not repeat `{observed_call}`; it is not shown to tell the two versions \
                 apart. First derive an input on which the changed code behind \
                 `{discriminator}` gives another result."
            )),
        }
    }
}

/// Build the assertion the repair should add, from the borrowed call shape,
/// gated by a static reachability verdict against the named discriminator
/// (issue #4105).
///
/// The borrowed assertion supplies only the observed call (`applyDiscount(100,
/// 100)`), which is what makes the target concrete. Its expected literal and
/// matcher belong to a different, weaker check: the projection only runs for
/// weakly-exposed findings, so by construction the borrowed assertion does not
/// pin the changed behavior. Re-using its literal under `toBe` fabricated
/// assertions such as `expect(result).toBe(50)` from `toBeGreaterThan(50)`.
/// Static evidence cannot know the right expected value, so the shape uses the
/// same `expected` placeholder as the Rust assertion shapes.
///
/// Reachability (#4105):
/// - No comparison in the discriminator → the observed shape stands unchanged.
/// - A comparison that the observed call is not shown to meet → the same
///   placeholder as below, failed closed (#22231).
/// - The observed call input hits the boundary → the observed shape stands
///   (landed behavior for boundary-hitting fixtures).
/// - The observed call input provably does NOT hit the boundary → a
///   placeholder shape naming the boundary (repo convention
///   `/* boundary input for <discriminator> */`) replaces the observed input;
///   the caller fails the packet closed via the shared validator.
/// - The boundary operand is an unresolved named constant
///   (`amount == DISCOUNT_THRESHOLD`) and no argument is that constant → the
///   same placeholder, failed closed (#4215). A constant is never bound by a
///   call argument, so unlike a parameter-named boundary (`amount >=
///   threshold`) "undecided" here means the observed input is unrelated to
///   the boundary, not that it might bind to it.
#[cfg(test)]
pub(crate) fn typescript_target_assertion_shape(
    family: &crate::domain::ProbeFamily,
    observed: &str,
    missing_discriminator: Option<&str>,
    owner_name: Option<&str>,
) -> TargetAssertionShape {
    typescript_target_assertion_shape_with_boundary_input(
        family,
        observed,
        missing_discriminator,
        owner_name,
        None,
    )
}

/// [`typescript_target_assertion_shape`] with the analysis-side boundary
/// input fact and no parameter-pair fact.
#[cfg(test)]
pub(crate) fn typescript_target_assertion_shape_with_boundary_input(
    family: &crate::domain::ProbeFamily,
    observed: &str,
    missing_discriminator: Option<&str>,
    owner_name: Option<&str>,
    boundary_input: Option<&TypeScriptBoundaryInputFact>,
) -> TargetAssertionShape {
    typescript_target_assertion_shape_with_boundary_facts(
        family,
        observed,
        missing_discriminator,
        owner_name,
        boundary_input,
        None,
        None,
    )
}

/// [`typescript_target_assertion_shape`] with the analysis-side boundary
/// facts. The input fact only ever replaces a non-delegatable verdict
/// (`Misses`, an unresolved constant, or an undecided binding) with a
/// concrete boundary input; it never overrides an observed input that hits
/// the boundary, and it applies only when it names the same comparison: the
/// discriminator's receiver is the fact's parameter, its boundary operand is
/// the fact's operand (text-equal constant or equal integer literal), the
/// operator is equality, and the observed call has an argument at the
/// fact's position.
///
/// The parameter-pair fact (#4759) is the only way a plain-identifier
/// boundary (`amount == threshold`) is judged: it binds both sides to call
/// positions, the observed integer-literal arguments there decide Hits or
/// Misses, and a miss is re-derived by giving the receiver the boundary's
/// argument. Without the fact, or without literal arguments, the packet
/// fails closed.
pub(crate) fn typescript_target_assertion_shape_with_boundary_facts(
    family: &crate::domain::ProbeFamily,
    observed: &str,
    missing_discriminator: Option<&str>,
    owner_name: Option<&str>,
    boundary_input: Option<&TypeScriptBoundaryInputFact>,
    boundary_parameters: Option<&TypeScriptBoundaryParametersFact>,
    selected_nested_callee: Option<&str>,
) -> TargetAssertionShape {
    let expected_clause = match family {
        crate::domain::ProbeFamily::ErrorPath => ".toThrow(expected)",
        _ => ".toBe(expected)",
    };
    let normalized = observed_owner_value(observed, owner_name);
    // Inspect the selected observation before normalization can discard its
    // outer callee, or substitute the generic whole-result refusal.
    if matches!(family, crate::domain::ProbeFamily::Predicate)
        && let Some(discriminator) = missing_discriminator
            .map(str::trim)
            .filter(|d| !d.is_empty())
        && let Some(callee) = selected_nested_callee.map(str::to_owned).or_else(|| {
            unverified_nested_owner_callee(observed, owner_name).or_else(|| match &normalized {
                ObservedOwnerValue::Text(text) if text != observed => {
                    unverified_nested_owner_callee(text, owner_name)
                }
                _ => None,
            })
        })
    {
        return TargetAssertionShape::UnverifiedNestedOwner {
            shape: format!(
                "expect({callee}(/* boundary input for {discriminator} */)){expected_clause}"
            ),
            discriminator: discriminator.to_string(),
        };
    }
    // #16458, #16502: a shape repeats only the owner call's own value. A
    // wrapper call (`Math.max(owner(100), 100)`) or an operator around the
    // call (`owner(100) > 0`) gives the owner call; comments are removed; any
    // other value that calls the owner gives no concrete shape.
    let observed = match normalized {
        ObservedOwnerValue::Text(text) => text,
        ObservedOwnerValue::NotWholeOwnerCall => {
            let owner = owner_name
                .map(str::trim)
                .filter(|owner| !owner.is_empty())
                .unwrap_or("owner");
            let input = missing_discriminator
                .map(str::trim)
                .filter(|d| !d.is_empty())
                .map_or_else(
                    || "input that reaches the changed behavior".to_string(),
                    |d| format!("boundary input for {d}"),
                );
            return TargetAssertionShape::NotWholeOwnerCall {
                shape: format!("expect({owner}(/* {input} */)){expected_clause}"),
                owner: owner.to_string(),
            };
        }
    };
    let observed = observed.as_str();
    let observed_shape = TargetAssertionShape::Observed {
        shape: format!("expect({observed}){expected_clause}"),
    };
    let Some(discriminator) = missing_discriminator
        .map(str::trim)
        .filter(|d| !d.is_empty())
    else {
        return observed_shape;
    };
    let call = observed_owner_call(observed, owner_name);
    let wait = if holds_awaited_value(observed) {
        "await "
    } else {
        ""
    };
    // A `typeof` kind test is met by a value of that kind at the guard's
    // parameter, whatever the observed oracle looks like (#11196).
    if let Some(kind) = typeof_kind_of_discriminator(discriminator)
        && let Some(owner) = owner_name.map(str::trim).filter(|owner| !owner.is_empty())
    {
        return TargetAssertionShape::KindInput {
            shape: format!(
                "expect({owner}(/* {} */)){expected_clause}",
                typeof_kind_example(kind)
            ),
            observed_call: observed.to_string(),
            discriminator: discriminator.to_string(),
            kind: kind.to_string(),
        };
    }
    let Some(call) = call else {
        return observed_shape;
    };
    let Some(comparison) = parse_static_comparison(discriminator, boundary_parameters) else {
        // A member-path operand (mutable object property, enum member) is
        // never resolved to a value here, so the observed call is not shown
        // to hit the boundary: fail closed (#9107).
        // Any other comparison (`order.total == 100`, `n % 2 == 0`) is met only
        // by a call that writes the boundary (#22231).
        if let Some(operand) = unresolved_member_boundary(discriminator)
            .or_else(|| unshown_comparison_operand(discriminator, &call))
        {
            return TargetAssertionShape::UnboundOperand {
                shape: format!(
                    "expect({}(/* boundary input for {discriminator} */)){expected_clause}",
                    call.callee
                ),
                observed_call: observed.to_string(),
                discriminator: discriminator.to_string(),
                operand,
            };
        }
        return observed_shape;
    };
    let placeholder_shape = || {
        format!(
            "expect({}(/* boundary input for {discriminator} */)){expected_clause}",
            call.callee
        )
    };
    let reach = static_argument_reaches_boundary(&call, &comparison, boundary_parameters);
    if matches!(reach, BoundaryReach::Misses)
        && let Some((boundary_call, value)) =
            derived_parameter_boundary_call(&call, &comparison, boundary_parameters)
        && let StaticBoundary::Parameter(operand) = &comparison.boundary
    {
        return TargetAssertionShape::DerivedBoundary {
            shape: format!("expect({wait}{boundary_call}){expected_clause}"),
            observed_call: observed.to_string(),
            boundary_call: format!("{wait}{boundary_call}"),
            discriminator: discriminator.to_string(),
            operand: operand.clone(),
            value,
        };
    }
    if !matches!(reach, BoundaryReach::Hits)
        && let Some(fact) = boundary_input
        && let Some(boundary_call) = derived_boundary_call(&call, &comparison, fact)
    {
        return TargetAssertionShape::DerivedBoundary {
            shape: format!("expect({wait}{boundary_call}){expected_clause}"),
            observed_call: observed.to_string(),
            boundary_call: format!("{wait}{boundary_call}"),
            discriminator: discriminator.to_string(),
            operand: fact.operand.clone(),
            value: fact.value,
        };
    }
    match reach {
        BoundaryReach::Hits => observed_shape,
        BoundaryReach::Undecided if some_argument_hits(&call, &comparison) => observed_shape,
        // A call that is not shown to hit the boundary repeats a check that
        // may pass on both versions (#22231).
        BoundaryReach::Undecided => TargetAssertionShape::UnboundOperand {
            shape: placeholder_shape(),
            observed_call: observed.to_string(),
            discriminator: discriminator.to_string(),
            operand: comparison.receiver.clone(),
        },
        BoundaryReach::Misses => TargetAssertionShape::Unreachable {
            shape: placeholder_shape(),
            observed_call: observed.to_string(),
            discriminator: discriminator.to_string(),
        },
        BoundaryReach::UnresolvedConstant(constant) => TargetAssertionShape::UnresolvedBoundary {
            shape: placeholder_shape(),
            observed_call: observed.to_string(),
            discriminator: discriminator.to_string(),
            constant,
        },
        BoundaryReach::UnboundOperand(operand) => TargetAssertionShape::UnboundOperand {
            shape: placeholder_shape(),
            observed_call: observed.to_string(),
            discriminator: discriminator.to_string(),
            operand,
        },
    }
}

/// The owner call that `observed` holds. `f(3)!`, `(f(3) as T)` and `await f(3)`
/// have the value of the call inside, so that call is judged (#22231). A thunk
/// (`() => f(3)`) is run by its matcher.
fn observed_owner_call(observed: &str, owner_name: Option<&str>) -> Option<StaticCall> {
    parse_static_call_expression(observed)
        .or_else(|| {
            value_preserving_core(observed)
                .filter(|_| !is_thunk(observed))
                .and_then(parse_static_call_expression)
        })
        .filter(|call| call_callee_is_owner(&call.callee, owner_name))
}

/// The owner call of `observed` when it holds the boundary value but nothing
/// shows that the comparison reads it there (`f(99, 10)` for `x == 10`), or the
/// boundary is a keyword (`f(null)`). An exact check of such a call that the
/// test has already is not worth a second.
fn call_with_an_unplaced_boundary(
    observed: &str,
    owner_name: Option<&str>,
    discriminator: &str,
    boundary_parameters: Option<&TypeScriptBoundaryParametersFact>,
) -> Option<StaticCall> {
    let call = observed_owner_call(observed, owner_name)?;
    let unplaced = match parse_static_comparison(discriminator, boundary_parameters) {
        Some(comparison) => matches!(
            static_argument_reaches_boundary(&call, &comparison, boundary_parameters),
            BoundaryReach::Undecided
        ),
        None => split_static_comparison(discriminator).is_some(),
    };
    unplaced.then_some(call)
}

/// The kind a `typeof <operand> == "<kind>"` discriminator tests.
fn typeof_kind_of_discriminator(discriminator: &str) -> Option<&str> {
    let rest = discriminator.trim().strip_prefix("typeof ")?;
    let (operand, kind) = rest.split_once(" == ")?;
    // Only a plain identifier (a parameter of the owner) can be witnessed by
    // an argument; a member read or a local is never credited, so it must not
    // be offered a kind-input shape that no test can close.
    let mut chars = operand.trim().chars();
    let plain = chars
        .next()
        .is_some_and(|ch| ch.is_alphabetic() || matches!(ch, '_' | '$'))
        && chars.all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '$'));
    if !plain {
        return None;
    }
    let kind = kind.trim().strip_prefix('"')?.strip_suffix('"')?;
    (!kind.is_empty() && kind.chars().all(|ch| ch.is_ascii_alphabetic())).then_some(kind)
}

/// The argument placeholder for a value of a `typeof` kind, with an example.
fn typeof_kind_example(kind: &str) -> String {
    match kind {
        "function" => "a function value, e.g. () => value".to_string(),
        "string" => "a string value, e.g. 'value'".to_string(),
        "number" => "a number value, e.g. 1".to_string(),
        "boolean" => "a boolean value, e.g. true".to_string(),
        "object" => "an object value, e.g. {}".to_string(),
        "undefined" => "undefined".to_string(),
        other => format!("a value whose typeof is \"{other}\""),
    }
}

/// A statically parseable call expression: `callee(arg, ...)`.
struct StaticCall {
    callee: String,
    args: Vec<String>,
}

/// Parse a plain call expression `name(a, b)` (dotted callee allowed).
///
/// Returns `None` for anything else — variables (`result`), member tails
/// (`login('alice').length`), or wrapped calls (`wrap(login('alice'))`) — so
/// reachability stays undecided instead of binding the wrong expression.
fn parse_static_call_expression(expr: &str) -> Option<StaticCall> {
    let expr = expr.trim();
    let open = expr.find('(')?;
    #[cfg(feature = "lang-typescript")]
    if let Some(call) = crate::analysis::language::whole_call(expr) {
        let (callee, args) = call?;
        return Some(StaticCall {
            callee: static_callee(&callee)?,
            args,
        });
    }
    // Without the parser, or for text that it does not read. Quote- and escape-aware scan for the first `(`'s matching close; the
    // expression only counts as one static call when that close is the final
    // character (rejects compounds like `login('a') + login('b')` and
    // `login('ab')('c')`).
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut matching_close = None;
    for (i, ch) in expr[open..].char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' | '`' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    matching_close = Some(open + i);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = matching_close?;
    if close != expr.len() - 1 {
        return None;
    }
    let callee = static_callee(&expr[..open])?;
    let inner = &expr[open + 1..close];
    let args = if inner.trim().is_empty() {
        Vec::new()
    } else {
        split_top_level_args(inner)
    };
    Some(StaticCall { callee, args })
}

/// `name` or `object.name`.
fn static_callee(text: &str) -> Option<String> {
    let callee = text.trim();
    let mut chars = callee.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$');
    (first_ok && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '$')))
        .then(|| callee.to_string())
}

/// The first argument of a non-owner call that is itself one direct owner
/// call (#16458): `owner(100)` for `Math.max(owner(100), 100)`. `None` when
/// `observed` is not a call, already calls the owner, or wraps no owner call.
fn wrapped_owner_call_argument(observed: &str, owner_name: Option<&str>) -> Option<String> {
    let call = parse_static_call_expression(observed)?;
    if call_callee_is_owner(&call.callee, owner_name) {
        return None;
    }
    call.args.into_iter().find(|argument| {
        parse_static_call_expression(argument)
            .is_some_and(|inner| call_callee_is_owner(&inner.callee, owner_name))
    })
}

/// Check the whole observation before relying on the positional parser, whose
/// plain-call grammar excludes type arguments, trivia, and parentheses.
/// A repeated spelling is only a refusal signal, without a signature claim.
fn unverified_nested_owner_callee(_observed: &str, _owner_name: Option<&str>) -> Option<String> {
    #[cfg(feature = "lang-typescript")]
    {
        use crate::analysis::language::{NestedOwnerIdentity, nested_owner_call};
        if let Ok(callee) = nested_owner_call(_observed, NestedOwnerIdentity::Spelling(_owner_name))
        {
            return callee;
        }
    }
    // Keep the bounded lexical check when the TypeScript parser is unavailable
    // or cannot read the observation as an expression.
    let call = parse_static_call_expression(_observed)
        .filter(|call| call_callee_is_owner(&call.callee, _owner_name))?;
    call.args
        .iter()
        .any(|argument| mentions_same_callee_call(argument, &call.callee))
        .then(|| call.callee.clone())
}

/// Look for same-spelled calls inside arguments when syntax is unavailable.
fn mentions_same_callee_call(argument: &str, callee: &str) -> bool {
    let mut quote = None;
    let mut escaped = false;
    let mut skip_until = 0;
    for (index, ch) in argument.char_indices() {
        if index < skip_until {
            continue;
        }
        if let Some(current) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == current {
                quote = None;
            }
            continue;
        }
        if matches!(ch, '\'' | '"' | '\u{60}') {
            quote = Some(ch);
            continue;
        }
        let rest = &argument[index..];
        if let Some(comment) = rest.strip_prefix("/*") {
            skip_until = comment
                .find("*/")
                .map_or(argument.len(), |end| index + end + 4);
            continue;
        }
        if let Some(comment) = rest.strip_prefix("//") {
            skip_until = comment
                .find('\n')
                .map_or(argument.len(), |end| index + end + 2);
            continue;
        }
        let Some(tail) = rest.strip_prefix(callee).map(str::trim_start) else {
            continue;
        };
        let prefix = &argument[..index];
        let attached = prefix
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '$'))
            || prefix.trim_end().ends_with('.');
        if !attached && (tail.starts_with('(') || tail.starts_with("?.(")) {
            return true;
        }
    }
    false
}

/// Split call arguments on top-level commas, respecting nesting and quotes.
fn split_top_level_args(inner: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut current = String::new();
    let mut escaped = false;
    for ch in inner.chars() {
        match quote {
            Some(q) => {
                // `\"` inside a string neither closes it nor splits on a comma.
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == q {
                    quote = None;
                }
                current.push(ch);
            }
            None => match ch {
                '\'' | '"' | '`' => {
                    quote = Some(ch);
                    current.push(ch);
                }
                '(' | '[' | '{' => {
                    depth += 1;
                    current.push(ch);
                }
                ')' | ']' | '}' => {
                    depth = depth.saturating_sub(1);
                    current.push(ch);
                }
                ',' if depth == 0 => {
                    args.push(current.trim().to_string());
                    current.clear();
                }
                _ => current.push(ch),
            },
        }
    }
    if !current.trim().is_empty() {
        args.push(current.trim().to_string());
    }
    args
}

/// The observed oracle expression counts as owner evidence only when its
/// callee resolves to the finding's owner short name (dotted callees compare
/// by their last segment). Without an owner identity the reachability verdict
/// is refused — never judged.
fn call_callee_is_owner(callee: &str, owner_name: Option<&str>) -> bool {
    let Some(owner) = owner_name.map(str::trim).filter(|o| !o.is_empty()) else {
        return false;
    };
    callee == owner
        || callee
            .rsplit('.')
            .next()
            .is_some_and(|short| short == owner)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StaticComparisonOp {
    Equal,        // == / ===
    NotEqual,     // != / !==
    GreaterEqual, // >=
    LessEqual,    // <=
    Greater,      // >
    Less,         // <
}

impl StaticComparisonOp {
    /// The operator with its operands swapped: `a >= b` is `b <= a`.
    fn mirrored(self) -> Self {
        match self {
            Self::Equal | Self::NotEqual => self,
            Self::GreaterEqual => Self::LessEqual,
            Self::LessEqual => Self::GreaterEqual,
            Self::Greater => Self::Less,
            Self::Less => Self::Greater,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum StaticBoundary {
    Int(i64),
    Str(String),
    /// A constant-shaped operand (`DISCOUNT_THRESHOLD`) with no value in the
    /// finding evidence.
    Constant(String),
    /// A plain lowercase identifier (`threshold`): possibly an owner
    /// parameter the call binds, possibly a module value (#4759).
    Parameter(String),
}

impl StaticBoundary {
    /// Whether two literals are one value at run time. Integers are JavaScript
    /// numbers, so `9007199254740993` is `9007199254740992`.
    fn runs_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Int(left), Self::Int(right)) => {
                (*left as f64).to_bits() == (*right as f64).to_bits()
            }
            _ => self == other,
        }
    }
}

struct StaticComparison {
    receiver: String,
    receiver_is_length: bool,
    op: StaticComparisonOp,
    boundary: StaticBoundary,
}

/// Static verdict of the observed call input against the discriminator.
#[derive(Debug, Eq, PartialEq)]
enum BoundaryReach {
    Hits,
    Misses,
    Undecided,
    /// The boundary is a named constant that no argument names.
    UnresolvedConstant(String),
    /// The boundary is a plain identifier the observed call is not shown to
    /// bind to a concrete value.
    UnboundOperand(String),
}

/// Split a discriminator at its first comparison operator into trimmed
/// `(left, op, right)` sides.
fn split_static_comparison(discriminator: &str) -> Option<(&str, StaticComparisonOp, &str)> {
    const OPS: [(&str, StaticComparisonOp); 8] = [
        ("===", StaticComparisonOp::Equal),
        ("!==", StaticComparisonOp::NotEqual),
        ("==", StaticComparisonOp::Equal),
        ("!=", StaticComparisonOp::NotEqual),
        (">=", StaticComparisonOp::GreaterEqual),
        ("<=", StaticComparisonOp::LessEqual),
        (">", StaticComparisonOp::Greater),
        ("<", StaticComparisonOp::Less),
    ];
    let mut best: Option<(usize, usize, StaticComparisonOp)> = None;
    for (symbol, op) in OPS {
        if let Some(position) = discriminator.find(symbol) {
            let better = match best {
                None => true,
                Some((best_position, best_len, _)) => {
                    position < best_position
                        || (position == best_position && symbol.len() > best_len)
                }
            };
            if better {
                best = Some((position, symbol.len(), op));
            }
        }
    }
    let (position, len, op) = best?;
    let left = discriminator[..position].trim();
    let right = discriminator[position + len..].trim();
    Some((left, op, right))
}

/// A dotted member path (`pricingConfig.discountThreshold`,
/// `DiscountTier.Volume`, `config.length`): its value can be a mutable object
/// property or an enum member, neither of which this projection resolves
/// (#9107). Receiver `.length` probes never reach this check: they parse as
/// comparisons or sit opposite a literal.
fn is_unresolved_member_operand(operand: &str) -> bool {
    let operand = operand.trim();
    let mut segments = operand.split('.');
    let first_ok = segments.next().is_some_and(is_plain_identifier);
    let mut rest = 0usize;
    let rest_ok = segments.all(|segment| {
        rest += 1;
        is_plain_identifier(segment)
    });
    first_ok && rest_ok && rest >= 1
}

/// The member-path operand of an otherwise unparseable discriminator, so the
/// packet fails closed instead of keeping the observed shape (#9107).
fn unresolved_member_boundary(discriminator: &str) -> Option<String> {
    let (left, _, right) = split_static_comparison(discriminator)?;
    // A member path opposite a literal or constant is the receiver, not the
    // boundary (`order.total >= 100`), so only the boundary position counts.
    let is_boundary_side = |side: &str, other: &str| {
        is_unresolved_member_operand(side)
            && parse_static_literal(other).is_none()
            && !is_constant_shaped_operand(other)
    };
    if is_boundary_side(right, left) {
        Some(right.to_string())
    } else if is_boundary_side(left, right) {
        Some(left.to_string())
    } else {
        None
    }
}

/// The compared side of a discriminator that [`parse_static_comparison`] does
/// not read, unless an argument of the call writes the other side
/// (`total({ price: 100 })` for `item.price == 100`).
fn unshown_comparison_operand(discriminator: &str, call: &StaticCall) -> Option<String> {
    let (left, _, right) = split_static_comparison(discriminator)?;
    let (operand, boundary) = if parse_static_literal(left).is_some() {
        (right, left)
    } else {
        (left, right)
    };
    let written = call
        .args
        .iter()
        .any(|argument| writes_operand(&without_digit_separators(argument), boundary));
    (!written).then(|| operand.to_string())
}

/// `text` with `1_000` written as `1000`.
fn without_digit_separators(text: &str) -> String {
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    let mut plain = String::with_capacity(text.len());
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        if c != '_' || !digit(plain.chars().next_back()) || !digit(rest.peek().copied()) {
            plain.push(c);
        }
    }
    plain
}

/// Whether `text` holds `operand` as a whole word or literal.
fn writes_operand(text: &str, operand: &str) -> bool {
    let in_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.');
    !operand.is_empty()
        && text.match_indices(operand).any(|(at, _)| {
            !text[..at].ends_with(|c: char| in_word(c) || c == '-')
                && !text[at + operand.len()..].starts_with(in_word)
        })
}

/// Whether a missing check names a value the owner gives (`return value ==
/// n + 1`, `v == n + 1` for a field), not an input to meet.
fn names_a_result(family: &ProbeFamily, discriminator: &str) -> bool {
    split_static_comparison(discriminator).is_some_and(|(left, _, _)| {
        left == "return value" || !matches!(family, ProbeFamily::Predicate)
    })
}

/// Whether an exact check of the observed call is the repair of a weak one,
/// where the missing check names a result. A result that is an ordering
/// comparison (`adult == age >= 18`) also needs the literal argument that it
/// compares with (`18`), because elsewhere both versions often agree.
fn exact_check_of_call_is_the_repair(discriminator: &str, call: &StaticCall) -> bool {
    let Some((_, _, right)) = split_static_comparison(discriminator) else {
        return false;
    };
    // Not a shift, an arrow, a type argument or an element.
    let text = right.replace("=>", "").replace(">>", "").replace("<<", "");
    let orders = text.match_indices(['<', '>']).any(|(at, _)| {
        text[at + 1..].starts_with(|c: char| c == '=' || c.is_ascii_digit())
            || (text[..at].ends_with(' ') && text[at + 1..].starts_with(' '))
    });
    // `n - 1 >= 10` compares with `10`, not with the `1` of its other side.
    let compares_with = |literal: &str| {
        right
            .split(|c: char| "<>=!&|?:(),".contains(c))
            .any(|side| side.trim() == literal)
    };
    !orders
        || call
            .args
            .iter()
            .map(|argument| argument.trim())
            .any(|argument| {
                argument.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '"' | '\''))
                    && compares_with(argument)
            })
}

/// Parse a discriminator like `user.length == 3` into a static comparison.
///
/// Conservative: only `<ident>` / `<ident>.length` receivers and int, plain
/// string, constant-shaped (`UPPER_CASE`), or plain identifier boundaries are
/// recognized; anything else stays undecided. A literal or constant side is
/// preferred as the boundary in either operand order, so `LIMIT == amount`
/// never reads `amount` as the boundary.
fn parse_static_comparison(
    discriminator: &str,
    boundary_parameters: Option<&TypeScriptBoundaryParametersFact>,
) -> Option<StaticComparison> {
    let (left, op, right) = split_static_comparison(discriminator)?;
    // The analysis side keeps operand order (`DISCOUNT_THRESHOLD <= amount`
    // becomes `DISCOUNT_THRESHOLD == amount`), so a boundary written first
    // is read with the operator mirrored (#4215 review).
    // A parameter-pair fact naming both sides is the analysis side's own
    // reading that both are read-only owner parameters (#4759 review): a
    // CONSTANT_CASE parameter would otherwise parse as a module constant
    // and close the packet the emitted fact is evidence for. The fact's own
    // module rules (plain positional bindings, read-only, changed line runs
    // on every call) already held when it was emitted, and the packet still
    // judges only through integer-literal arguments at the fact's positions.
    if boundary_parameters.is_some_and(|fact| {
        (fact.parameter == left && fact.operand == right)
            || (fact.parameter == right && fact.operand == left)
    }) {
        return static_parameter_pair_comparison(left, op, right);
    }
    static_comparison_from(left, op, right, false)
        .or_else(|| static_comparison_from(right, op.mirrored(), left, false))
        .or_else(|| static_comparison_from(left, op, right, true))
}

/// Both comparison sides are the parameter-pair fact's own parameters, so
/// both are plain identifiers by the fact's parse; read them as parameters
/// regardless of name shape (#4759 review).
fn static_parameter_pair_comparison(
    receiver: &str,
    op: StaticComparisonOp,
    boundary_raw: &str,
) -> Option<StaticComparison> {
    let receiver_is_length = parse_static_receiver(receiver)?;
    is_plain_identifier(boundary_raw).then(|| StaticComparison {
        receiver: receiver.trim().to_string(),
        receiver_is_length,
        op,
        boundary: StaticBoundary::Parameter(boundary_raw.to_string()),
    })
}

fn static_comparison_from(
    receiver: &str,
    op: StaticComparisonOp,
    boundary_raw: &str,
    identifier_boundary: bool,
) -> Option<StaticComparison> {
    let receiver_is_length = parse_static_receiver(receiver)?;
    let boundary = if identifier_boundary {
        is_parameter_shaped_operand(boundary_raw)
            .then(|| StaticBoundary::Parameter(boundary_raw.to_string()))
    } else {
        parse_static_literal(boundary_raw).or_else(|| {
            is_constant_shaped_operand(boundary_raw)
                .then(|| StaticBoundary::Constant(boundary_raw.to_string()))
        })
    }?;
    Some(StaticComparison {
        receiver: receiver.trim().to_string(),
        receiver_is_length,
        op,
        boundary,
    })
}

/// Recognize `<ident>` or `<ident>.length` receivers; other shapes (member
/// chains, index expressions) are not statically decidable. Returns whether
/// the receiver is a `.length` probe.
fn parse_static_receiver(receiver: &str) -> Option<bool> {
    if is_plain_identifier(receiver) {
        return Some(false);
    }
    let stem = receiver.strip_suffix(".length")?;
    if is_plain_identifier(stem) {
        Some(true)
    } else {
        None
    }
}

fn is_plain_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$');
    first_ok && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

/// A quoted string literal without escape sequences. Escapes make the static
/// length and byte-for-byte equality unreliable, so they fail open instead.
fn parse_plain_string_literal(raw: &str) -> Option<String> {
    let quote = raw.chars().next()?;
    if quote != '\'' && quote != '"' {
        return None;
    }
    if raw.chars().count() < 2 || !raw.ends_with(quote) {
        return None;
    }
    let inner = &raw[1..raw.len() - 1];
    // Escapes and an inner matching quote make the static length and
    // byte-for-byte equality unreliable, so they fail open instead.
    if inner.contains('\\') || inner.contains(quote) {
        return None;
    }
    Some(inner.to_string())
}

fn parse_static_literal(raw: &str) -> Option<StaticBoundary> {
    if let Some(value) = parse_integer_literal(raw) {
        return Some(StaticBoundary::Int(value));
    }
    parse_plain_string_literal(raw).map(StaticBoundary::Str)
}

/// An integer literal as `i64`, reading JavaScript numeric separators
/// (`5_000`) the way the analysis-side boundary input does. A separator
/// must sit between two digits.
fn parse_integer_literal(raw: &str) -> Option<i64> {
    if !raw.contains('_') {
        return raw.parse::<i64>().ok();
    }
    // JavaScript rejects separators in a legacy leading-zero literal.
    if raw.trim_start_matches(['-', '+']).starts_with('0') {
        return None;
    }
    let bytes = raw.as_bytes();
    let separators_between_digits = bytes.iter().enumerate().all(|(index, byte)| {
        *byte != b'_'
            || (index > 0
                && bytes[index - 1].is_ascii_digit()
                && bytes.get(index + 1).is_some_and(u8::is_ascii_digit))
    });
    if !separators_between_digits {
        return None;
    }
    raw.replace('_', "").parse::<i64>().ok()
}

/// A constant-shaped operand: leading ASCII uppercase, then uppercase, digits,
/// or `_` only. Mirrors the analysis-side `is_constant_shaped_operand`
/// (typescript classifier, #4104-E3). A lowercase identifier is NOT treated
/// as a constant: it may name a parameter the observed arguments bind to.
fn is_constant_shaped_operand(operand: &str) -> bool {
    operand.starts_with(|ch: char| ch.is_ascii_uppercase())
        && operand
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
}

/// A plain identifier that could name a parameter: not constant-shaped and
/// not a value keyword (`true`, `null`, `undefined`, `NaN`, `Infinity`),
/// whose comparisons this projection leaves undecided as before.
fn is_parameter_shaped_operand(operand: &str) -> bool {
    const VALUE_KEYWORDS: [&str; 7] = [
        "true",
        "false",
        "null",
        "undefined",
        "NaN",
        "Infinity",
        "this",
    ];
    is_plain_identifier(operand)
        && !is_constant_shaped_operand(operand)
        && !VALUE_KEYWORDS.contains(&operand)
}

/// Whether the argument that the changed comparison reads is a literal that is
/// strictly equal to none of `values`. A call that leaves the argument out,
/// passes `undefined` (a default may replace it), spreads, or passes any other
/// spelling (`NaN`, `1.0`, a template, an escape) is not decided.
fn argument_equals_none(call: &StaticCall, index: usize, values: [&str; 2]) -> bool {
    if call
        .args
        .iter()
        .take(index + 1)
        .any(|argument| argument.trim_start().starts_with("..."))
    {
        return false;
    }
    let Some(argument) = call.args.get(index).map(|argument| argument.trim()) else {
        return false;
    };
    if let Some(argument) = parse_static_literal(argument) {
        return values.iter().all(|value| {
            parse_static_literal(value).is_none_or(|value| !value.runs_as(&argument))
        });
    }
    match argument {
        "null" | "true" | "false" => !values.contains(&argument),
        "{}" | "[]" => true,
        // A fraction. `f64` also parses the names `nan` and `inf`.
        _ => {
            argument
                .trim_start_matches('-')
                .starts_with(|c: char| c.is_ascii_digit() || c == '.')
                && argument
                    .parse::<f64>()
                    .is_ok_and(|value| value.is_finite() && value.fract() != 0.0)
        }
    }
}

fn apply_static_comparison(op: StaticComparisonOp, lhs: i64, rhs: i64) -> bool {
    match op {
        StaticComparisonOp::Equal => lhs == rhs,
        StaticComparisonOp::NotEqual => lhs != rhs,
        StaticComparisonOp::GreaterEqual => lhs >= rhs,
        StaticComparisonOp::LessEqual => lhs <= rhs,
        StaticComparisonOp::Greater => lhs > rhs,
        StaticComparisonOp::Less => lhs < rhs,
    }
}

/// Statically decide whether the observed call's argument satisfies the
/// discriminator comparison.
///
/// The discriminator receiver binds to the observed argument only when the
/// call has exactly one argument: without signature evidence a multi-argument
/// binding would be a guess, and a wrong "cannot reach" verdict is worse than
/// no verdict. An unresolved constant boundary is judged before that binding:
/// it fails the packet closed at any arity unless some argument IS the
/// constant, because a wrong actionable packet is worse than a missed one.
///
/// A plain-identifier boundary is decided only through the parameter-pair
/// fact (#4759); otherwise it fails closed as unbound at any arity.
fn static_argument_reaches_boundary(
    call: &StaticCall,
    comparison: &StaticComparison,
    boundary_parameters: Option<&TypeScriptBoundaryParametersFact>,
) -> BoundaryReach {
    if let StaticBoundary::Constant(name) = &comparison.boundary {
        // Which parameter the constant is given to is not known here.
        if call.args.iter().any(|argument| argument.trim() == name) {
            return BoundaryReach::Undecided;
        }
        return BoundaryReach::UnresolvedConstant(name.clone());
    }
    if let StaticBoundary::Parameter(name) = &comparison.boundary {
        return match parameter_argument_values(call, comparison, boundary_parameters) {
            Some((_, receiver, boundary)) => {
                if apply_static_comparison(comparison.op, receiver, boundary) {
                    BoundaryReach::Hits
                } else {
                    BoundaryReach::Misses
                }
            }
            None => BoundaryReach::UnboundOperand(name.clone()),
        };
    }
    match static_literal_argument_reaches_boundary(call, comparison) {
        Some(true) => BoundaryReach::Hits,
        Some(false) => BoundaryReach::Misses,
        None => BoundaryReach::Undecided,
    }
}

/// The observed call with the fact's argument replaced by the boundary
/// value, when the fact names exactly this comparison. `None` keeps the
/// existing verdict.
fn derived_boundary_call(
    call: &StaticCall,
    comparison: &StaticComparison,
    fact: &TypeScriptBoundaryInputFact,
) -> Option<String> {
    if comparison.receiver_is_length
        || comparison.op != StaticComparisonOp::Equal
        || comparison.receiver != fact.parameter
    {
        return None;
    }
    let operand_matches = match &comparison.boundary {
        StaticBoundary::Constant(name) => *name == fact.operand,
        StaticBoundary::Int(value) => {
            *value == fact.value && parse_integer_literal(&fact.operand) == Some(*value)
        }
        StaticBoundary::Str(_) | StaticBoundary::Parameter(_) => false,
    };
    if !operand_matches || fact.index >= call.args.len() || !call_positions_are_stable(call) {
        return None;
    }
    let args: Vec<String> = call
        .args
        .iter()
        .enumerate()
        .map(|(index, argument)| {
            if index == fact.index {
                fact.value.to_string()
            } else {
                argument.clone()
            }
        })
        .collect();
    Some(format!("{}({})", call.callee, args.join(", ")))
}

/// A spread argument shifts every later position; refuse to bind. An escape
/// anywhere in the arguments makes the split uncertain, and a rebuilt call
/// copies the other arguments verbatim, so refuse that too.
fn call_positions_are_stable(call: &StaticCall) -> bool {
    !call
        .args
        .iter()
        .any(|argument| argument.trim_start().starts_with("...") || argument.contains('\\'))
}

/// The receiver's argument position and the integer-literal arguments bound
/// to `(receiver, boundary)` when the parameter-pair fact names exactly this
/// comparison and both observed arguments are integer literals. `None` means
/// the binding is not shown.
fn parameter_argument_values(
    call: &StaticCall,
    comparison: &StaticComparison,
    fact: Option<&TypeScriptBoundaryParametersFact>,
) -> Option<(usize, i64, i64)> {
    let StaticBoundary::Parameter(boundary) = &comparison.boundary else {
        return None;
    };
    if comparison.receiver_is_length || !call_positions_are_stable(call) {
        return None;
    }
    let (receiver_index, boundary_index) = fact?.positions_for(&comparison.receiver, boundary)?;
    let receiver = parse_integer_literal(call.args.get(receiver_index)?.trim())?;
    let boundary = parse_integer_literal(call.args.get(boundary_index)?.trim())?;
    Some((receiver_index, receiver, boundary))
}

/// The observed call with the receiver's argument replaced by the
/// boundary's value, so an equality discriminator holds (#4759). Only for
/// an equality comparison the parameter-pair fact binds to literals.
fn derived_parameter_boundary_call(
    call: &StaticCall,
    comparison: &StaticComparison,
    fact: Option<&TypeScriptBoundaryParametersFact>,
) -> Option<(String, i64)> {
    if comparison.op != StaticComparisonOp::Equal {
        return None;
    }
    let (receiver_index, _, boundary) = parameter_argument_values(call, comparison, fact)?;
    let args: Vec<String> = call
        .args
        .iter()
        .enumerate()
        .map(|(index, argument)| {
            if index == receiver_index {
                boundary.to_string()
            } else {
                argument.clone()
            }
        })
        .collect();
    Some((format!("{}({})", call.callee, args.join(", ")), boundary))
}

/// `Some(true)` reaches a literal boundary, `Some(false)` provably does not,
/// `None` is undecided.
fn static_literal_argument_reaches_boundary(
    call: &StaticCall,
    comparison: &StaticComparison,
) -> Option<bool> {
    match call.args.as_slice() {
        [argument] => static_literal_reaches_boundary(argument.trim(), comparison),
        _ => None,
    }
}

/// Whether one of several arguments would hit the boundary if it were the
/// compared one. Which argument that is stays unknown without the signature.
fn some_argument_hits(call: &StaticCall, comparison: &StaticComparison) -> bool {
    call.args
        .iter()
        .map(|argument| argument.trim())
        .any(|argument| {
            matches!(&comparison.boundary, StaticBoundary::Constant(name) if name == argument)
                || static_literal_reaches_boundary(argument, comparison) == Some(true)
        })
}

fn static_literal_reaches_boundary(argument: &str, comparison: &StaticComparison) -> Option<bool> {
    if comparison.receiver_is_length {
        let text = parse_plain_string_literal(argument)?;
        let StaticBoundary::Int(boundary) = comparison.boundary else {
            return None;
        };
        // JavaScript `String.prototype.length` counts UTF-16 code units, not
        // Unicode scalar values; the two differ outside the BMP (e.g. emoji).
        let length = text.encode_utf16().count() as i64;
        return Some(apply_static_comparison(comparison.op, length, boundary));
    }
    match &comparison.boundary {
        StaticBoundary::Int(boundary) => {
            let value = parse_integer_literal(argument)?;
            Some(apply_static_comparison(comparison.op, value, *boundary))
        }
        StaticBoundary::Constant(_) | StaticBoundary::Parameter(_) => None,
        StaticBoundary::Str(boundary) => {
            let value = parse_plain_string_literal(argument)?;
            match comparison.op {
                StaticComparisonOp::Equal => Some(value == *boundary),
                StaticComparisonOp::NotEqual => Some(value != *boundary),
                // Relational comparisons over strings are not statically
                // decided here.
                _ => None,
            }
        }
    }
}

/// The thrown variant named by a throws discriminator, when it is a
/// specific error class that a toThrow edit naming that class can pin.
///
/// The generic `Error` class is refused: `toThrow(Error)` accepts every
/// thrown error, so it cannot discriminate one variant from another.
fn thrown_error_variant(discriminator: &str) -> Option<String> {
    let rest = discriminator.trim().strip_prefix("throws ")?;
    let variant = rest.split_whitespace().next()?;
    let tail = rest[variant.len()..].trim();
    if !tail.is_empty() && !tail.starts_with("matching ") {
        return None;
    }
    if variant == "Error" {
        return None;
    }
    let mut segments = variant.split('.');
    let first = segments.next()?;
    if !first.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
        return None;
    }
    if !is_plain_identifier(first) || !segments.all(is_plain_identifier) {
        return None;
    }
    Some(variant.to_string())
}

/// The specific thrown variant a bare `toThrow()` / `toThrowError()` test
/// can be strengthened to pin (#12953), or `None` when the finding is not
/// that shape. A bare throw check carries no `typescript_oracle_expected`,
/// but for an error-path change the missing discriminator itself names the
/// thrown variant, so the repair target is concrete without borrowing an
/// expected value from another assertion. For the generic `Error` class the
/// target is the plain literal message instead (see `thrown_error_message`).
fn bare_throw_variant_target(
    finding: &Finding,
    related_test: &crate::domain::RelatedTest,
) -> Option<String> {
    if finding.probe.family != ProbeFamily::ErrorPath {
        return None;
    }
    if let Some(class) = swapped_class_target(finding, related_test) {
        return Some(class);
    }
    if related_test.oracle_kind != OracleKind::BroadError {
        return None;
    }
    let oracle = related_test.oracle.as_deref()?;
    if !oracle.contains(".toThrow()") && !oracle.contains(".toThrowError()") {
        return None;
    }
    let discriminator = &finding.activation.missing_discriminators.first()?.value;
    thrown_error_variant(discriminator).or_else(|| {
        thrown_error_message(
            discriminator,
            &finding.probe.expression,
            evidence_value(finding, "typescript_error_message_pin: "),
        )
    })
}

/// The class a test that already checks the message of the changed `throw` can
/// name as well (#22006). The analyzer states it only when the change swaps one
/// built-in class for a sibling and the call of every such test certainly runs
/// the changed `throw`.
fn swapped_class_target(
    finding: &Finding,
    related_test: &crate::domain::RelatedTest,
) -> Option<String> {
    let class = single_evidence_value(finding, "typescript_error_class_pin: ")?;
    let discriminator = &finding.activation.missing_discriminators.first()?.value;
    let reference = single_evidence_value(finding, "typescript_oracle_evidence_ref: ")?;
    let named = proof_row(finding, reference)?;
    (named.file == related_test.file
        && named.line == related_test.line
        && related_test.oracle_kind == OracleKind::ExactErrorVariant
        && thrown_error_variant(discriminator).as_deref() == Some(class))
    .then(|| class.to_string())
}

/// The quoted message literal a bare `toThrow()` can be strengthened to pin
/// when the throws discriminator names the generic `Error` class with a
/// literal message (`throws Error matching 'division by zero'`).
///
/// `toThrow(Error)` cannot discriminate, but `toThrow('<message>')` checks the
/// thrown message, which the changed `new Error('<message>')` fixes. The
/// discriminator's literal is only the first quoted string on the changed
/// line, so the changed line itself must be exactly `throw new Error('<message>')`
/// with that one literal as the whole argument: a lookup key
/// (`new Error(t('key'))`), a ternary or a `||` fallback would pin a string
/// the error may not carry. The message must be plain text (letters, digits,
/// spaces and `_ - , . :`) with a word of at least three letters, so the
/// emitted string needs no escaping and a substring match on it is not
/// trivially satisfied. The analyzer's `typescript_error_message_pin` fact
/// must name the same message: it is emitted only at the owner's sole throw
/// site and only when the old side cannot satisfy the same substring check
/// (a pure addition, or an old message that does not contain the new one).
/// Anything else stays `None`.
fn thrown_error_message(
    discriminator: &str,
    changed_line: &str,
    pinned: Option<&str>,
) -> Option<String> {
    let rest = discriminator
        .trim()
        .strip_prefix("throws Error matching ")?;
    let quote = rest.chars().next().filter(|c| *c == '\'' || *c == '"')?;
    let body = rest.strip_prefix(quote)?.strip_suffix(quote)?;
    let plain =
        |c: char| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-' | ',' | '.' | ':');
    let has_word = body
        .split(|c: char| !c.is_ascii_alphabetic())
        .any(|word| word.len() >= 3);
    if !has_word || body.len() > 120 || !body.chars().all(plain) {
        return None;
    }
    let statement = changed_line.trim();
    let statement = statement.strip_suffix(';').unwrap_or(statement).trim_end();
    let argument = statement
        .strip_prefix("throw new Error(")?
        .strip_suffix(')')?
        .trim();
    if argument != format!("{quote}{body}{quote}") || pinned != Some(body) {
        return None;
    }
    Some(format!("'{body}'"))
}

/// Project a TypeScript preview finding into a `GapRecord` for validator
/// consumption, applying all §1.2 preconditions (G-A through G-H).
///
/// Returns `None` when a pre-projection guard fails. Target refusals retain an
/// ineligible diagnostic record. Only `Ok(())` from the shared validator
/// leads to a readiness flip.
///
/// # Preconditions checked (fail-closed)
/// - G-A: `actionability_category == "incomplete_repair_packet"`
/// - G-C: no named TypeScript limitation, plus a non-dynamic oracle with
///   `expected_value_or_variant` present (`typescript_oracle_expected` evidence),
///   or a bare `toThrow()` whose discriminator names a specific thrown variant
/// - G-D: oracle-eligible relation (not `ambiguous_related_test`; verified by G-A)
/// - G-E: non-empty `missing_discriminators` list (a target shape exists)
/// - G-F: no cross-language bridge limitation evidence present
/// - G-G (#4105): the observed oracle call input must reach — or be statically
///   undecidable against — the named discriminator boundary. A provably
///   non-reaching input keeps the record projected with a boundary placeholder
///   shape but fails the packet closed (`agent_packet` ineligible). An
///   unresolved named-constant boundary fails closed the same way (#4215).
/// - G-H (#7514): a strong assertion refused as an effect observer cannot
///   supply the repair shape; retain an ineligible diagnostic record.
pub(crate) fn typescript_gap_record_for(finding: &Finding) -> Option<GapRecord> {
    // Base-side evidence names a line the candidate no longer has (#7689),
    // so it is never a repair target (#3281).
    if !finding.is_candidate_actionable() {
        return None;
    }
    // G-0 (#5531): the capability table is the authority for whether this
    // finding's analysis scope may route repair. A repo-mode run has no
    // `repair_routing` cell for TypeScript/JavaScript (absent = `not_proven`),
    // so a repo-scoped finding never becomes a repair packet, however complete
    // the diff-shaped evidence looks.
    let mode = finding.analysis_mode()?;
    // A finding with no language cannot be matched to a cell: fail closed.
    let language = finding.language?;
    if !state_establishes_capability(cell_state(language, mode, CapabilityFamily::RepairRouting)) {
        return None;
    }
    // G-A: only the terminal `incomplete_repair_packet` branch is eligible.
    let category = evidence_value(finding, "actionability_category: ")?;
    if category != "incomplete_repair_packet" {
        return None;
    }

    // An unresolved repair owner withholds the packet. When the analysis
    // also confirmed a nested owner call, continue only so that refusal can
    // name the reason; its shape is never eligible. A nested call found by
    // spelling alone could be a shadowing local, so it does not speak here.
    let unresolved_owner =
        evidence_value(finding, "typescript_repair_owner_identity: ") == Some("unresolved");
    if (unresolved_owner
        && evidence_value(finding, "typescript_oracle_nested_owner_call: ").is_none())
        || has_named_typescript_limitation(finding)
    {
        return None;
    }

    // A related row whose family-relevant assertion has a different strength
    // than the strongest assertion in its test (#5525, RIPR-SPEC-0224) is
    // not the row the delegation rules were established on: the target row
    // and verify command below are chosen by row strength. Fail closed so no
    // card becomes agent-packet eligible because of family selection.
    // A test that checks only what the function returns is no such choice when
    // another one already checks the changed `throw` (#22006): the rows that
    // check no error are never chosen below.
    let selection_moved = has_moved_assertion_selection(finding);
    if selection_moved
        && (single_evidence_value(finding, "typescript_error_class_pin: ").is_none()
            || finding
                .evidence
                .iter()
                .filter_map(|line| line.strip_prefix("typescript_assertion_selection: "))
                .any(|line| !line.starts_with("no_error_path_relevant_assertion ")))
    {
        return None;
    }

    // #10704: infection the classifier did not establish (`unknown` / `no`)
    // never yields a delegatable packet; the shared validator below stays the
    // only flip authority.
    if finding
        .evidence
        .iter()
        .any(|line| line.starts_with("typescript_infection: "))
    {
        return None;
    }

    // G-D: oracle-eligible relation is guaranteed by G-A (ambiguous_related_test
    // is a different category and is excluded above). Verify also that there is
    // actually a related test with an oracle-eligible file we can use. The row
    // is resolved before G-C because a bare `toThrow()` target (#12953) is
    // read from it.
    let related_test =
        crate::output::related_test_miss::typescript_script_preview_related_test(finding)?;
    let test_file = related_test.file.display().to_string().replace('\\', "/");
    if test_file.is_empty() {
        return None;
    }

    // G-C: non-dynamic oracle: `typescript_oracle_expected` must be present,
    // except for a bare `toThrow()` on an error-path change whose missing
    // discriminator names a specific thrown variant (#12953): that variant
    // is the concrete repair target, so no borrowed expected value is needed.
    let bare_variant = bare_throw_variant_target(finding, related_test);
    let adds_class = swapped_class_target(finding, related_test).is_some();
    if selection_moved && !adds_class {
        return None;
    }
    let oracle_expected = evidence_value(finding, "typescript_oracle_expected: ");
    if oracle_expected.is_none_or(|value| value.is_empty()) && bare_variant.is_none() {
        return None;
    }
    // Fail-closed: if any dynamic-assertion limitation was emitted, stay preview.
    if finding
        .evidence
        .iter()
        .any(|line| line == "typescript_limitation: typescript_dynamic_assertion_unresolved")
    {
        return None;
    }

    // G-E: the finding must have at least one named missing discriminator
    // (the `missing_target_shape` guard in actionability.rs already passed,
    // but we double-check here so the projection is self-contained).
    if finding.activation.missing_discriminators.is_empty() {
        return None;
    }

    // G-F: no unresolved cross-language oracle visibility limitation.
    if finding.evidence.iter().any(|line| {
        line.starts_with("route_cross_language_oracle_visibility_limitation:")
            || line.starts_with("typescript_bun_bridge_verdict:")
            || line
                .starts_with("typescript_limitation: typescript_cross_language_bridge_unresolved")
    }) {
        return None;
    }

    // Derive `canonical_gap_id` from the finding id (§3.2).
    // The finding id is already content-addressed with path normalized \→/ in
    // `fingerprint_probe_id` — we reuse the last two segments (family:fp8)
    // and prepend `gap:typescript:`.
    // F13: normalize before hashing (the finding id already has / separators,
    // but we defensively strip any remaining backslashes from the id string).
    let canonical_gap_id = typescript_canonical_gap_id(&finding.id);

    // Build verify command from evidence (§3.1 — existing producer).
    let verify_command = evidence_value(finding, "typescript_verify_command: ")?;
    if verify_command.is_empty() {
        return None;
    }

    // Build repair_route from the finding (§3.1 — test file from related test).
    // The route_kind is derived from the probe family / missing discriminator.
    let missing_discriminator = finding
        .activation
        .missing_discriminators
        .first()
        .map(|d| d.value.clone());
    let owner_name = typescript_owner_name(finding).map(str::to_owned);
    // The declaration proof describes the oracle's own test registration.
    // Another file never shares it. Another row of the same file (an
    // equal-strength test the shared selector kept first, #11228) shares it
    // only for the owner's own name, and only when the producer proved that
    // name's import is the file's sole binding; any other spelling may be
    // rebound in the target test, so it needs the target row's own proof.
    let proof_ref = single_evidence_value(finding, "typescript_oracle_evidence_ref: ");
    let proof_in_target = proof_ref
        .and_then(|reference| proof_row(finding, reference))
        .is_some_and(|row| {
            std::ptr::eq(row, related_test)
                || (row.file == related_test.file
                    && repair_callable(finding).is_some_and(|name| {
                        Some(name) == typescript_owner_name(finding)
                            && single_evidence_value(finding, "typescript_repair_file_binding: ")
                                == Some(name)
                            && single_evidence_value(finding, "typescript_oracle_observed: ")
                                .is_some_and(|observed| names_only(observed, name))
                    }))
        });
    let callable = if proof_in_target {
        repair_callable(finding)
    } else {
        typescript_owner_name(finding)
    };
    let original = single_evidence_value(finding, "typescript_oracle_observed: ")?;
    let witnessed = proof_in_target && selected_call_witness(finding).is_some();
    // A call without the witnessed callable is not projected. It withholds
    // the packet like an unresolved owner, keeping the original observation
    // only so a nested-call refusal can still name the reason.
    let projected = match single_evidence_value(finding, "typescript_repair_observed_call: ") {
        Some(projected) => parse_static_call_expression(projected)
            .is_some_and(|call| witnessed && Some(call.callee.as_str()) == callable)
            .then_some(projected),
        None => (!witnessed
            || parse_static_call_expression(original)
                .is_none_or(|call| Some(call.callee.as_str()) == callable))
        .then_some(original),
    };
    let unresolved_owner = unresolved_owner || projected.is_none();
    let observed = projected.unwrap_or(original);
    let route_kind = typescript_route_kind_for(&finding.probe.family);
    // Target shape + static reachability of the observed call input against
    // the named discriminator boundary (#4105): a packet must not present a
    // provably non-reaching observed input as the shape for the boundary —
    // an agent following it verbatim would duplicate a non-discriminating
    // assertion.
    let boundary_input = typescript_boundary_input_fact(finding);
    let boundary_parameters = typescript_boundary_parameters_fact(finding);
    let target_shape = typescript_target_assertion_shape_with_boundary_facts(
        &finding.probe.family,
        observed,
        missing_discriminator.as_deref(),
        callable,
        boundary_input.as_ref(),
        boundary_parameters.as_ref(),
        evidence_value(finding, "typescript_oracle_nested_owner_call: "),
    );
    // Where the missing check names a result, a weak check of the call
    // (`read(x) > 0`) is repaired by an exact one, and a strong check would
    // only be repeated (#22231).
    let target_shape = match (&target_shape, missing_discriminator.as_deref()) {
        (TargetAssertionShape::UnboundOperand { observed_call, .. }, Some(discriminator))
            if names_a_result(&finding.probe.family, discriminator) =>
        {
            let call = parse_static_call_expression(observed_call);
            let observed_shape = typescript_target_assertion_shape_with_boundary_facts(
                &finding.probe.family,
                observed,
                None,
                callable,
                None,
                None,
                None,
            );
            match call {
                Some(call)
                    if related_test.oracle_strength == OracleStrength::Strong
                        || !exact_check_of_call_is_the_repair(discriminator, &call) =>
                {
                    TargetAssertionShape::RepeatedCheck {
                        shape: format!(
                            "expect({}(/* input on which the change shows */)).toBe(expected)",
                            call.callee
                        ),
                        observed_call: observed_call.clone(),
                        discriminator: discriminator.to_string(),
                    }
                }
                _ => observed_shape,
            }
        }
        _ => target_shape,
    };
    // A shape that introduces a new call of the owner's own name, after a
    // value-only oracle, is covered by the producer's proof that the name's
    // import is its sole binding in the oracle's file, when the packet
    // targets that same file.
    let file_bound_owner = callable.is_some()
        && callable == typescript_owner_name(finding)
        && single_evidence_value(finding, "typescript_repair_file_binding: ") == callable
        && proof_ref
            .and_then(|reference| proof_row(finding, reference))
            .is_some_and(|row| row.file == related_test.file);
    let target_shape = match missing_discriminator.as_deref() {
        Some(discriminator) => {
            let facts = local_call::BoundaryFacts {
                finding,
                discriminator,
                input: boundary_input.as_ref(),
                parameters: boundary_parameters.as_ref(),
            };
            if is_plain_identifier(original) && finding.probe.family != ProbeFamily::ErrorPath {
                // A local's call may name other locals of its own test.
                let own_test = proof_ref
                    .and_then(|reference| proof_row(finding, reference))
                    .is_some_and(|row| std::ptr::eq(row, related_test));
                let target = callable.filter(|name| {
                    file_bound_owner
                        && (own_test
                            || single_evidence_value(finding, "typescript_oracle_local_call: ")
                                .is_some_and(|call| names_only(call, name)))
                });
                local_call::judge_local_call(
                    &facts,
                    target_shape,
                    target,
                    related_test,
                    proof_ref.and_then(|reference| proof_row(finding, reference)),
                    typescript_owner_name(finding),
                )
            } else {
                local_call::refuse_keyword_miss(&facts, target_shape, observed, callable)
            }
        }
        None => target_shape,
    };
    let target_shape = refuse_boundary_on_local(
        finding,
        target_shape,
        observed,
        missing_discriminator.as_deref(),
        callable,
    );
    let target_shape = refuse_repeat_for_strictness_edit(
        finding,
        target_shape,
        observed,
        missing_discriminator.as_deref(),
        callable,
    );
    let checked_exactly = |row: &RelatedTest| {
        row.oracle_strength == OracleStrength::Strong && row.oracle_kind == OracleKind::ExactValue
    };
    let target_shape = match (&target_shape, missing_discriminator.as_deref()) {
        (TargetAssertionShape::Observed { .. }, Some(discriminator))
            if finding.probe.family == ProbeFamily::Predicate
                && !names_a_result(&finding.probe.family, discriminator)
                && checked_exactly(
                    proof_ref
                        .and_then(|reference| proof_row(finding, reference))
                        .unwrap_or(related_test),
                ) =>
        {
            match call_with_an_unplaced_boundary(
                observed,
                callable,
                discriminator,
                boundary_parameters.as_ref(),
            ) {
                Some(call) => TargetAssertionShape::RepeatedCheck {
                    shape: format!(
                        "expect({}(/* boundary input for {discriminator} */)).toBe(expected)",
                        call.callee
                    ),
                    observed_call: observed.to_string(),
                    discriminator: discriminator.to_string(),
                },
                None => target_shape,
            }
        }
        _ => target_shape,
    };
    if unresolved_owner
        && !matches!(
            target_shape,
            TargetAssertionShape::UnverifiedNestedOwner { .. }
        )
    {
        return None;
    }
    // #7514: a strong assertion rejected by the effect observation guard has
    // no confirmed static link to the effect. Do not offer its borrowed shape
    // as a ready repair. Keep weaker-oracle strengthening and
    // other families on their existing paths; the shared validator below
    // consumes this refusal through normal projection eligibility.
    let unconfirmed_effect = matches!(
        finding.probe.family,
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion
    ) && related_test.oracle_strength == OracleStrength::Strong
        && finding.ripr.reveal.observe.state != StageState::Yes;
    // #12953: a bare `toThrow()` packet pins the named thrown variant
    // instead of the generic `toThrow(expected)` placeholder.
    let bare_variant_shape = bare_variant.as_ref().and_then(|variant| {
        evidence_value(finding, "typescript_oracle_observed: ").and_then(|observed| {
            match observed_owner_value(observed, callable) {
                ObservedOwnerValue::Text(observed) => {
                    Some(format!("expect({observed}).toThrow({variant})"))
                }
                ObservedOwnerValue::NotWholeOwnerCall => None,
            }
        })
    });
    let assertion_shape = if bare_variant_shape.is_some() {
        bare_variant_shape.filter(|_| !unconfirmed_effect)
    } else {
        (!unconfirmed_effect).then(|| target_shape.shape().to_string())
    };
    // #17346: paste-ready only in the related test's own assertion style.
    let style = assertion_style::assertion_style(finding, related_test.oracle.as_deref());
    let rejection = related_test
        .oracle
        .as_deref()
        .is_some_and(assertion_style::is_rejection_assertion);
    // RIPR-SPEC-0243 rule 9c (#21887): the shape awaits an `async` owner.
    let call_result = single_evidence_value(finding, "typescript_repair_call_result: ");
    let observed_result = single_evidence_value(finding, "typescript_repair_observed_result: ");
    let related_check = related_test
        .oracle
        .as_deref()
        .map(|text| assertion_style::RelatedCheck {
            text,
            expected: evidence_value(finding, "typescript_oracle_expected: "),
            reads_a_structure: ["return [", "return {"]
                .iter()
                .any(|built| finding.probe.expression.trim_start().starts_with(built))
                // A local usually holds that whole result. One that holds a
                // primitive part compares the same either way.
                && (is_plain_identifier(observed)
                    || parse_static_call_expression(observed.trim_start_matches("await "))
                        .is_some_and(|call| call_callee_is_owner(&call.callee, callable))),
        });
    let has_shape = assertion_shape.is_some();
    let assertion_shape = assertion_shape.and_then(|shape| match call_result {
        None if rejection => Some(assertion_style::respell_rejection(&shape, style)),
        None => Some(assertion_style::respell_beside(
            &shape,
            style,
            related_check,
        )),
        Some("promise") => {
            assertion_style::respell_awaited(&shape, style, related_check, |value| {
                if parse_static_call_expression(value)
                    .is_some_and(|call| call_callee_is_owner(&call.callee, callable))
                {
                    return Some(true);
                }
                match observed_result {
                    Some("pending") if is_plain_identifier(value) => Some(true),
                    Some("settled") => Some(false),
                    _ => None,
                }
            })
        }
        // An async iterator is not settled by `await`.
        Some(_) => None,
    });
    let unawaitable = has_shape && assertion_shape.is_none();
    // A value comparison cannot hold where the call rejects, and which of the
    // two the boundary does is not decided.
    let boundary_may_reject = call_result == Some("promise")
        && evidence_value(finding, "typescript_repair_boundary_result: ") == Some("may_reject")
        && assertion_style::is_value_comparison(target_shape.shape());
    let assertion_shape = assertion_shape.filter(|_| !boundary_may_reject);
    let mut stop_conditions = vec![
        "Stop if the gap record is no longer present or loses agent-packet eligibility."
            .to_string(),
        "Stop if the verification command cannot run from this workspace.".to_string(),
    ];
    if let Some(boundary_stop) = target_shape.boundary_stop_condition() {
        stop_conditions.push(boundary_stop);
    }
    if adds_class {
        stop_conditions.push(
            "Stop if the edit would drop the message the test already checks: add the class as a \
             second assertion."
                .to_string(),
        );
    } else if call_result == Some("promise")
        && let Some(owner) = callable
        && assertion_shape
            .as_deref()
            .is_some_and(|shape| shape.contains("await "))
    {
        stop_conditions.push(format!(
            "`{owner}` is `async`, so the assertion awaits its promise. Stop if the test \
             callback that would hold it cannot be `async`, or if the call rejects: then assert \
             the rejection instead."
        ));
    }
    if bare_variant.is_some() {
        stop_conditions.push(
            "Stop if the observed call throws from a different `throw` than the changed one."
                .to_string(),
        );
    }

    let repair_route = GapRepairRoute {
        route_kind: route_kind.to_string(),
        target_file: Some(test_file.clone()),
        related_test: Some(format!("{test_file}::{}", related_test.name)),
        assertion_shape,
        missing_discriminator,
        changed_behavior: None,
        target_line: if related_test.line > 0 {
            Some(related_test.line as u64)
        } else {
            None
        },
        inspection_command: None,
        proposed_target: None,
        stop_conditions,
    };

    // Anchor: probe location + owner from the finding.
    let probe_file = finding
        .probe
        .location
        .file
        .display()
        .to_string()
        .replace('\\', "/");
    let probe_line = finding.probe.location.line as u64;
    let anchor = GapAnchor {
        file: Some(probe_file),
        line: Some(probe_line),
        owner: owner_name,
        dedupe_fingerprint: Some(finding.id.clone()),
        changed_expression: None,
    };

    // Projection eligibility: agent_packet eligible through the normal
    // complete-contract path, unless the observed call input provably does
    // not reach the named discriminator boundary (#4105). Then the shared
    // validator fails the packet closed while the placeholder shape still
    // names the boundary — a complete packet must not instruct a duplicate
    // of a non-discriminating assertion.
    let target_ineligibility = if unconfirmed_effect {
        Some(
            "identify an effect-observing assertion before this repair can be handed to an \
             agent: the strong borrowed assertion is not confirmed to observe the changed effect"
                .to_string(),
        )
    } else {
        target_shape
            .packet_ineligibility_reason()
            .or_else(|| local_call::no_room_for_a_second_check(finding, related_test))
            .or_else(|| {
                let owner = callable.unwrap_or("the changed function");
                if boundary_may_reject {
                    return Some(format!(
                        "`{owner}` may reject at this boundary. If it does, assert the rejection; \
                     ripr does not credit that check yet, so this finding can stay"
                    ));
                }
                unawaitable.then(|| {
                format!(
                    "write an assertion that waits for the result of `{}` before this repair can \
                     be handed to an agent: its call is asynchronous, and ripr has no awaited \
                     spelling for the related assertion's form",
                    owner
                )
            })
            })
    };
    // A value-only assertion such as expect(result) introduces no callable.
    // Any eligible route that does introduce or borrow a call must carry the
    // declaration proof for this precise oracle and callable.
    if target_ineligibility.is_none()
        && !witnessed
        && !(is_plain_identifier(original)
            && finding.probe.family != ProbeFamily::ErrorPath
            && (file_bound_owner || matches!(target_shape, TargetAssertionShape::Observed { .. })))
    {
        return None;
    }
    let mut projection_eligibility = BTreeMap::new();
    projection_eligibility.insert(
        "agent_packet".to_string(),
        ProjectionEligibility {
            eligible: target_ineligibility.is_none(),
            reason: target_ineligibility.unwrap_or_else(|| {
                "TypeScript preview complete-contract projection (RIPR-SPEC-0087)".to_string()
            }),
        },
    );

    // Evidence IDs: the finding's own id.
    let evidence_ids = vec![finding.id.clone()];

    let mut record = GapRecord {
        source_currentness: Some(finding.source_currentness.as_str().to_string()),
        gap_id: finding.id.clone(),
        canonical_gap_id,
        seam_id: None,
        kind: "typescript_preview_boundary".to_string(),
        language: language.as_str().to_string(),
        language_status: "preview".to_string(),
        scope: "diff".to_string(),
        evidence_class: "weakly_exposed".to_string(),
        gap_state: "unknown".to_string(),
        policy_state: "preview".to_string(),
        repairability: "repairable".to_string(),
        repair_route: Some(repair_route),
        static_limit_kind: None,
        static_limit_detail: None,
        static_limits: Vec::new(),
        anchor: Some(anchor),
        evidence_ids,
        projection_eligibility,
        verification_commands: vec![verify_command.to_string()],
        command_specs: None,
        receipt_command: None,
        regeneration_commands: Vec::new(),
        receipt: None,
        safe_gate_predicate: None,
        authority_boundary: TS_AUTHORITY_BOUNDARY.to_string(),
        typescript_package_root: evidence_value(finding, "typescript_package_root: ")
            .map(ToString::to_string),
        verify_cwd: crate::output::typescript_preview_card::typescript_nested_verify_cwd(finding),
        project_verify: None,
        finding_summary: None,
    };
    // Receipt command (RIPR-SPEC-0079 `canonical_receipt_command` field rule):
    // the canonical `ripr receipt write …` form built by the shared receipt-write
    // owner from this record's canonical gap id, verify command, and default
    // preview receipt path. The gap ledger synthesizes the same string for the
    // same record, so the packet and the ledger agree. `ripr outcome` is a
    // movement command and must not appear here.
    record.receipt_command = Some(preview_receipt_write_command(&record));
    // #11691 parity (RIPR-SPEC-0088 §PR8): `unknown` is reserved for
    // non-promotable preview findings. A projected packet that passes the
    // shared validator IS promotable, so the agent GapRecord must flip to
    // `actionable` on the same condition the JSON `preview_actionability`
    // surface uses; keeping the stale `unknown` here would make the agent
    // packet contradict the completed packet and hide a delegatable repair
    // from agent consumers.
    if crate::output::agent_seam_packets::validate_agent_gap_record_packet(&record).is_ok() {
        record.gap_state = "actionable".to_string();
    }
    Some(record)
}

/// Derive the content-addressed `gap:typescript:<probe_family>:<fp8>` canonical
/// gap id from the finding's existing content-addressed id (§3.2 / F13).
///
/// The finding id format is `probe:<path>:<family>:<fp8>`. We extract the
/// `<family>` and `<fp8>` segments and build `gap:typescript:<family>:<fp8>`.
/// This avoids introducing a new hash domain and reuses the existing SHA-256 fp8.
pub(crate) fn typescript_canonical_gap_id(finding_id: &str) -> String {
    // finding_id: "probe:src_discount.ts:typescript_preview:1a2b3c4d"
    // Normalize backslashes (defensive, finding ids should already use /).
    let normalized = finding_id.replace('\\', "/");
    // Split on `:` and pick the last two segments as family:fp8.
    let segments: Vec<&str> = normalized.splitn(4, ':').collect();
    if segments.len() == 4 {
        // segments[0]=probe, [1]=path, [2]=family, [3]=fp8
        let family = segments[2];
        let fp8 = segments[3];
        format!("gap:typescript:{family}:{fp8}")
    } else {
        // Fallback: use the whole normalized id as a slug.
        format!("gap:typescript:{normalized}")
    }
}

/// Map the probe family to a `GapRepairRoute` route_kind (§3.2).
///
/// Routes stay consistent with the Rust taxonomy — no new TS-only route kind.
fn typescript_route_kind_for(family: &crate::domain::ProbeFamily) -> &'static str {
    use crate::domain::ProbeFamily;
    match family {
        ProbeFamily::Predicate => "AddBoundaryAssertion",
        ProbeFamily::ReturnValue => "AddValueAssertion",
        ProbeFamily::ErrorPath => "AddErrorDiscriminator",
        ProbeFamily::FieldConstruction => "AddValueAssertion",
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion => "AddBoundaryAssertion",
        ProbeFamily::MatchArm | ProbeFamily::StaticUnknown => "AddBoundaryAssertion",
    }
}

/// Extract a value from the finding's evidence vec by prefix.
fn evidence_value<'a>(finding: &'a Finding, prefix: &str) -> Option<&'a str> {
    finding
        .evidence
        .iter()
        .find_map(|line| line.strip_prefix(prefix))
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

fn has_named_typescript_limitation(finding: &Finding) -> bool {
    finding
        .evidence
        .iter()
        .any(|line| line.starts_with("typescript_limitation: "))
}

/// The classifier's `typescript_assertion_selection:` disclosure: some row's
/// family-relevant assertion moved away from the strength-only pick.
fn has_moved_assertion_selection(finding: &Finding) -> bool {
    finding
        .evidence
        .iter()
        .any(|line| line.starts_with("typescript_assertion_selection: "))
}

/// Plain-words account of a dynamic-assertion block (limit from RIPR-SPEC-0085
/// §PR5; wording under RIPR-SPEC-0122) for the human surfaces: which test line holds the unresolved expected value and
/// which matcher receives it. The raw limitation id stays in evidence only.
pub(crate) fn typescript_dynamic_assertion_blocker(finding: &Finding) -> Option<String> {
    let sample = finding.evidence.iter().find_map(|line| {
        line.strip_prefix(
            "typescript_limitation_sample: typescript_dynamic_assertion_unresolved at ",
        )
    })?;
    let why = finding.evidence.iter().find_map(|line| {
        line.strip_prefix(
            "typescript_limitation_why: typescript_dynamic_assertion_unresolved \u{2014} the matcher `.",
        )
    });
    let matcher = why.and_then(|why| why.split_once("(...)`"));
    Some(match matcher {
        Some((name, rest)) if rest.starts_with(" expects `undefined`") => format!(
            "ripr cannot tell whether the test at `{}` covers this change: its `.{name}(...)` expects `undefined`, which ripr does not read as a fixed expected value",
            sample.trim()
        ),
        Some((name, rest))
            if rest.starts_with(" receives an object or array literal that contains variables") =>
        {
            format!(
                "ripr cannot tell whether the test at `{}` covers this change: its `.{name}(...)` expects an object or array literal that contains variables, so the expected value is not fixed",
                sample.trim()
            )
        }
        Some((name, _)) => format!(
            "ripr cannot tell whether the test at `{}` covers this change: its `.{name}(...)` compares against a variable or computed value, not a literal",
            sample.trim()
        ),
        None => format!(
            "ripr cannot tell whether the test at `{}` covers this change: it compares against a variable or computed value, not a literal",
            sample.trim()
        ),
    })
}

/// Plain-words account of a `toMatchObject(<scalar literal>)` block
/// (RIPR-SPEC-0250 rule 4; wording under RIPR-SPEC-0122): Vitest reads a
/// scalar expected value as plain equality and Jest rejects it, so ripr can
/// neither call the assertion too weak nor credit it.
pub(crate) fn typescript_match_object_scalar_blocker(finding: &Finding) -> Option<String> {
    let sample = finding.evidence.iter().find_map(|line| {
        line.strip_prefix(
            "typescript_limitation_sample: typescript_match_object_scalar_unresolved at ",
        )
    })?;
    Some(format!(
        "ripr cannot tell whether the test at `{}` covers this change: its `.toMatchObject(...)` compares against a scalar literal, which Vitest checks for plain equality and Jest rejects, so ripr does not know what it pins",
        sample.trim()
    ))
}

/// Plain-words account of the moved-assertion-selection refusal (guard from
/// RIPR-SPEC-0224; wording under RIPR-SPEC-0122): related tests whose assertions all check other behavior
/// make the target test ambiguous, so no packet is projected.
pub(crate) fn typescript_moved_selection_blocker(finding: &Finding) -> Option<String> {
    // A named limitation refuses projection before the selection guard, so it
    // is the first cause; do not name the later guard in its place.
    if has_named_typescript_limitation(finding) || !is_incomplete_repair_packet(finding) {
        return None;
    }
    let names: Vec<&str> = finding
        .evidence
        .iter()
        .filter_map(|line| line.strip_prefix("typescript_assertion_selection: "))
        .filter_map(|rest| {
            let (_, name) = rest.split_once(" (")?;
            name.strip_suffix(')')
        })
        .collect();
    let first = names.first()?;
    let (more, verb) = if names.len() > 1 {
        let verb = if names.len() == 2 {
            "asserts"
        } else {
            "assert"
        };
        (format!(" and {} more", names.len() - 1), verb)
    } else {
        (String::new(), "asserts")
    };
    Some(format!(
        "related test `{first}`{more} {verb} a different kind of behavior than this change, so ripr cannot safely choose which test to edit"
    ))
}

/// The plain reason a TypeScript/JavaScript preview finding has no repair
/// packet, when a guard above names one; `None` keeps the caller's wording.
pub(crate) fn typescript_advisory_blocker(finding: &Finding) -> Option<String> {
    // Both blockers explain an `incomplete_repair_packet` finding; a finding
    // in another actionability category (for example `missing_target_shape`)
    // keeps its own cause and route.
    if !is_incomplete_repair_packet(finding) {
        return None;
    }
    typescript_dynamic_assertion_blocker(finding)
        .or_else(|| typescript_match_object_scalar_blocker(finding))
        .or_else(|| typescript_moved_selection_blocker(finding))
}

/// The preview authority's own reason a TypeScript/JavaScript preview finding
/// projects no repair packet (`why_not_actionable`), for a finding no named
/// guard above explains. `check` quotes it beside the manual step instead of
/// claiming the finding has no gap ID (#16326): the finding does carry its
/// canonical gap, and `ripr agent repair` refuses it with the same reason.
pub(crate) fn typescript_not_actionable_reason(finding: &Finding) -> Option<String> {
    let reason = evidence_value(finding, "why_not_actionable: ")?.trim();
    (!reason.is_empty()).then(|| reason.to_string())
}

fn is_incomplete_repair_packet(finding: &Finding) -> bool {
    evidence_value(finding, "actionability_category: ") == Some("incomplete_repair_packet")
}

#[cfg(test)]
pub(crate) mod tests;

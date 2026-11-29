//! Static evaluation of a related test's exact-value assertion against the
//! seam owner's body (#6026).
//!
//! A related test that asserts `assert_eq!(owner(literal, ..), literal)` is
//! credited as a strong `exact_value` oracle even when the asserted literal
//! is statically wrong: both the arguments and the expected value are
//! literals, and the owner is frequently one pure integer expression that a
//! constant fold can evaluate. The wrong-value assert is a discriminator
//! pointing the wrong way — it fails at baseline and would pass under the
//! mutation the seam carries — yet static evidence closed the gap on it and
//! reported nothing weak or unknown. Per the repository invariant, a wrong
//! actionable repair signal is worse than a missed advisory finding, so the
//! fold's contradiction must be typed instead of credited.
//!
//! The existing integer entrypoints are fail-closed toward the current credit:
//! when the owner is not a free function of pure literal arithmetic, when any
//! argument or expected expression does not fold, or when anything about the
//! shape is unexpected, the verdict is [`ExactValueVerdict::NotEvaluable`]
//! and every consumer keeps today's behavior. Only a fold that completes and
//! contradicts the asserted relation downgrades the oracle, states the
//! contradiction in the receipt, and stops closing the gap. The downgrade
//! direction is always weaker for those entrypoints, so a fold bug can only
//! withhold their evidence.
//!
//! #8610 also reads a boolean result for a narrowly admitted direct assertion:
//! a whole comparison of primitive integer parameters/literals, called with
//! literal integer arguments. Only a completed, consistent boolean fold may
//! pass that new pin's consistency gate; unknown is never promotion evidence.

use crate::analysis::classify::oracle_owner_call_is_shadowed;
use crate::analysis::extract::{equality_assertion_arguments, outer_assertion_condition};
use crate::analysis::facts::TestFact as TestSummary;
use crate::analysis::facts::{FunctionSummary, SourceText};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file;
use crate::analysis::syntax::run_memo::{self, Product};
use ra_ap_syntax::{
    AstNode, ast, ast::HasArgList, ast::HasAttrs, ast::HasGenericArgs, ast::HasGenericParams,
    ast::HasName, ast::RangeItem,
};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::OnceLock;

/// The fixed disclosure a contradicted oracle carries in every evidence
/// summary: stage summaries, related-test records, and the outcome
/// receipt's contradiction detection all key on this exact prefix, so the
/// analysis producer and the receipt consumer share one contract string
/// instead of a token coincidence (#6026, #7007).
pub(crate) const CONTRADICTION_DISCLOSURE: &str =
    "assertion expected value contradicts static evaluation";

/// What static evaluation can say about one related test's equality
/// assertion against the seam owner's body.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum ExactValueVerdict {
    /// The assertion's operand relation is statically false: the owner folds
    /// to `evaluated` at the asserted literal arguments while the assertion
    /// pins `expected` (equality) or excludes `expected` (inequality). The
    /// test fails at baseline and is not evidence for the seam's behavior.
    Contradicted { expected: String, evaluated: i128 },
    /// The fold completed and agrees with the asserted relation.
    Consistent,
    /// Static evaluation is not possible for this pair. No claim either way;
    /// the current behavior (and its limitation) is retained.
    NotEvaluable,
}

/// Statically evaluate one oracle's equality assertion against `owner`'s
/// body. `owner` is the seam's owning function; `oracle_text` is the
/// assertion fact's text (for example
/// `assert_eq!(discounted_total(5_000, 5_000), 5_000)`).
pub(super) fn exact_value_assertion_verdict(
    owner: Option<&FunctionSummary>,
    oracle_text: &str,
    shadowed: bool,
) -> ExactValueVerdict {
    if shadowed {
        // A `let` binding of the owner's name in the test body shadows the
        // crate function; the bare call then folds against a body the
        // assertion never called.
        return ExactValueVerdict::NotEvaluable;
    }
    verdict_in(owner, oracle_text, &BTreeMap::new())
}

/// [`exact_value_assertion_verdict`] for an assertion of `test`. An rstest
/// case table runs its body once per `#[case(..)]` row, so each row's
/// literals are bound to the `#[case]` parameters and folded on their own:
/// one contradicted row fails at baseline and contradicts the whole test,
/// as a wrong literal does in a plain `#[test]`. Every row consistent is
/// consistent; anything else is not evaluable.
pub(super) fn exact_value_assertion_verdict_for_test(
    owner: Option<&FunctionSummary>,
    oracle_text: &str,
    test: &TestSummary,
    index: &RustIndex,
) -> ExactValueVerdict {
    let shadowed =
        owner.is_some_and(|owner| bare_owner_call_is_shadowed(test, owner, oracle_text, index));
    let Some(rows) = case_row_bindings(test) else {
        return exact_value_assertion_verdict(owner, oracle_text, shadowed);
    };
    if shadowed {
        return ExactValueVerdict::NotEvaluable;
    }
    let mut verdict = ExactValueVerdict::Consistent;
    for row in &rows {
        match verdict_in(owner, oracle_text, row) {
            contradicted @ ExactValueVerdict::Contradicted { .. } => return contradicted,
            ExactValueVerdict::NotEvaluable => verdict = ExactValueVerdict::NotEvaluable,
            ExactValueVerdict::Consistent => {}
        }
    }
    verdict
}

/// Consistency for #8610's already owner-admitted `assert!(owner(literal))`
/// or `assert!(!owner(literal))`. This never invents equality assertion text.
/// Qualified calls, let-bound results, parameterized tests and unread owner
/// shapes stay not evaluable; the caller must not raise their strength.
pub(super) fn boolean_assertion_verdict_for_test(
    owner: &FunctionSummary,
    oracle_text: &str,
    test: &TestSummary,
    index: &RustIndex,
) -> ExactValueVerdict {
    if bare_owner_call_is_shadowed(test, owner, oracle_text, index) {
        return ExactValueVerdict::NotEvaluable;
    }
    let Some(condition) = outer_assertion_condition(oracle_text) else {
        return ExactValueVerdict::NotEvaluable;
    };
    let (operand, expected) = match condition.trim().strip_prefix('!') {
        Some(negated) => (negated.trim_start(), false),
        None => (condition.trim(), true),
    };
    let Some(arguments) = owner_call_arguments(operand, &owner.name) else {
        return ExactValueVerdict::NotEvaluable;
    };
    let Some(actual) = fold_boolean_owner_call(owner, &arguments) else {
        return ExactValueVerdict::NotEvaluable;
    };
    if actual == expected {
        ExactValueVerdict::Consistent
    } else {
        ExactValueVerdict::Contradicted {
            expected: expected.to_string(),
            evaluated: i128::from(actual),
        }
    }
}

fn whole_integer_literal(text: &str) -> Option<i128> {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let tokens = tokenize(&masked)?;
    match tokens.as_slice() {
        [Token::Int(value)] => Some(*value),
        [Token::Symbol("-"), Token::Int(value)] => value.checked_neg(),
        _ => None,
    }
}

fn integer_literal_in_type(text: &str, ty: &str) -> Option<i128> {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let literal = masked.trim();
    if INTEGER_SUFFIXES
        .iter()
        .find(|suffix| literal.ends_with(**suffix))
        .is_some_and(|suffix| *suffix != ty)
    {
        return None;
    }
    let value = whole_integer_literal(text)?;
    let (low, high) = declared_integer_range(ty)?;
    (low..=high).contains(&value).then_some(value)
}

/// Reuse the fold only where integer comparison has primitive Rust semantics.
/// No arithmetic, overloadable operand, pointer-sized type or hidden statement
/// can obtain the new boolean credit from the fold's integer approximation.
pub(in crate::analysis) fn fold_boolean_owner_call(
    owner: &FunctionSummary,
    arguments: &[String],
) -> Option<bool> {
    let parse = parse_clean_source_file(owner.body.as_str())?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    if function
        .ret_type()?
        .syntax()
        .text()
        .to_string()
        .replace(' ', "")
        != "->bool"
    {
        return None;
    }
    let parameters = function.param_list()?;
    if parameters.self_param().is_some() || parameters.params().count() != arguments.len() {
        return None;
    }
    let mut names = Vec::new();
    let mut types = Vec::new();
    let mut values = Vec::new();
    for (parameter, argument) in parameters.params().zip(arguments) {
        let ty = parameter.ty()?.syntax().text().to_string();
        values.push(integer_literal_in_type(argument, &ty)?);
        let ast::Pat::IdentPat(name) = parameter.pat()? else {
            return None;
        };
        if name.pat().is_some() || name.ref_token().is_some() {
            return None;
        }
        names.push(name.name()?.text().to_string());
        types.push(ty);
    }
    let body = function.body()?;
    if body.stmt_list()?.statements().next().is_some() {
        return None;
    }
    let ast::Expr::BinExpr(comparison) = body.tail_expr()? else {
        return None;
    };
    if !matches!(comparison.op_kind(), Some(ast::BinaryOp::CmpOp(_))) {
        return None;
    }
    let left = comparison.lhs()?.syntax().text().to_string();
    let right = comparison.rhs()?.syntax().text().to_string();
    let parameter_type = |operand: &str| {
        let masked = crate::analysis::extract::mask_comments_and_strings(operand);
        let tokens = tokenize(&masked)?;
        match tokens.as_slice() {
            [Token::Ident(name)] => names
                .iter()
                .position(|parameter| parameter == name)
                .map(|position| types[position].as_str()),
            _ => None,
        }
    };
    match (parameter_type(&left), parameter_type(&right)) {
        (Some(left_type), Some(right_type)) if left_type == right_type => {}
        (Some(ty), None) => {
            integer_literal_in_type(&right, ty)?;
        }
        (None, Some(ty)) => {
            integer_literal_in_type(&left, ty)?;
        }
        _ => return None,
    }
    bool_value(fold_function_value(owner.body.as_str(), &values)?)
}

/// The `#[case]` parameter bindings of each `#[case(..)]` row of an rstest
/// test, each row value folded to an integer (a value that does not fold
/// binds nothing, so an operand naming it stays not evaluable). `None` when
/// the test has no case rows.
fn case_row_bindings(test: &TestSummary) -> Option<Vec<BTreeMap<String, i128>>> {
    if !test
        .attrs
        .iter()
        .any(|attr| attr.trim_start().starts_with("#[case"))
    {
        return None;
    }
    let source = format!("{}\n{}", test.attrs.join("\n"), test.body.as_str());
    let parse = parse_clean_source_file(&source)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let parameters: Vec<Option<String>> = function
        .param_list()?
        .params()
        .filter(|param| {
            param
                .attrs()
                .any(|attr| attr.simple_name().as_deref() == Some("case"))
        })
        .map(|param| match param.pat() {
            Some(ast::Pat::IdentPat(pat)) => pat.name().map(|name| name.text().to_string()),
            _ => None,
        })
        .collect();
    let empty = BTreeMap::new();
    let mut rows = Vec::new();
    for attr in function.attrs() {
        let Some(path) = attr.path() else {
            continue;
        };
        let path = path.syntax().text().to_string().replace(' ', "");
        if path != "case" && !path.starts_with("case::") {
            continue;
        }
        let Some(ast::Meta::TokenTreeMeta(meta)) = attr.meta() else {
            continue;
        };
        let tree = meta.token_tree()?.syntax().text().to_string();
        let inside = tree.strip_prefix('(')?.strip_suffix(')')?;
        let values = super::split_top_level_commas(inside);
        if values.len() != parameters.len() {
            return None;
        }
        let mut row = BTreeMap::new();
        for (parameter, value) in parameters.iter().zip(&values) {
            if let (Some(parameter), Some(value)) = (parameter, fold_expression(value, &empty)) {
                row.insert(parameter.clone(), value);
            }
        }
        rows.push(row);
    }
    (!rows.is_empty()).then_some(rows)
}

/// The fold of one equality assertion with `environment` binding names the
/// operands may use (an rstest row's parameters).
fn verdict_in(
    owner: Option<&FunctionSummary>,
    oracle_text: &str,
    environment: &BTreeMap<String, i128>,
) -> ExactValueVerdict {
    let Some(owner) = owner else {
        return ExactValueVerdict::NotEvaluable;
    };
    let Some((asserts_inequality, arguments)) = equality_assertion_shape(oracle_text) else {
        return ExactValueVerdict::NotEvaluable;
    };
    let [actual, expected, ..] = arguments.as_slice() else {
        return ExactValueVerdict::NotEvaluable;
    };
    let Some(call_arguments) = owner_call_arguments(actual, &owner.name) else {
        return ExactValueVerdict::NotEvaluable;
    };
    let mut values = Vec::with_capacity(call_arguments.len());
    for argument in &call_arguments {
        let Some(value) = fold_expression(argument, environment) else {
            return ExactValueVerdict::NotEvaluable;
        };
        values.push(value);
    }
    let Some(expected_value) = fold_expression(expected, environment) else {
        return ExactValueVerdict::NotEvaluable;
    };
    let Some(actual_value) = fold_owner_call(owner, &values) else {
        return ExactValueVerdict::NotEvaluable;
    };
    // `assert_eq!` fails at baseline exactly when the folded values differ;
    // `assert_ne!` fails exactly when they are equal.
    let contradicted = if asserts_inequality {
        actual_value == expected_value
    } else {
        actual_value != expected_value
    };
    if contradicted {
        ExactValueVerdict::Contradicted {
            expected: if environment.is_empty() {
                expected.trim().to_string()
            } else {
                expected_value.to_string()
            },
            evaluated: actual_value,
        }
    } else {
        ExactValueVerdict::Consistent
    }
}

/// The before/after comparison for a selected typed-pointer call. Preparing
/// the separating-input witness is lazy and shared by this owner pin, so
/// ordinary direct calls pay no grid scan and later assertions reuse it.
/// Call identity and assertion admission remain the caller's responsibility.
pub(in crate::analysis) struct PointerReturnChange {
    current: SourceText,
    before: String,
    after: String,
    baseline: OnceLock<Option<String>>,
}

impl PointerReturnChange {
    pub(in crate::analysis) fn new(
        owner: &FunctionSummary,
        before: Option<&str>,
        after: &str,
    ) -> Option<Self> {
        let before = before?;
        if before == after || owner.body.matches(after).count() != 1 {
            return None;
        }
        Some(Self {
            current: owner.body.clone(),
            before: before.to_string(),
            after: after.to_string(),
            baseline: OnceLock::new(),
        })
    }

    /// Refuse only a completed comparison that proves this call misses the
    /// change. Unknown folds and equivalent rewrites keep today's reading.
    pub(in crate::analysis) fn is_invisible_at_call(&self, call: &str) -> bool {
        let Some(baseline) = self.baseline.get_or_init(|| {
            let baseline = self.current.replacen(&self.after, &self.before, 1);
            OwnerFold::read(&self.current)
                .zip(OwnerFold::read(&baseline))
                .is_some_and(|(current, baseline)| {
                    versions_differ_on_small_inputs(&current, &baseline)
                })
                .then_some(baseline)
        }) else {
            return false;
        };
        let Some(open) = call.find('(') else {
            return false;
        };
        let Some(inside) = super::delimited_contents_at(call, open) else {
            return false;
        };
        let environment = BTreeMap::new();
        let mut values = Vec::new();
        for argument in super::split_top_level_commas(&inside) {
            let Some(value) = fold_expression(&argument, &environment) else {
                return false;
            };
            values.push(value);
        }
        match (
            fold_function_text(&self.current, &values),
            fold_function_text(baseline, &values),
        ) {
            (Some(changed), Some(unchanged)) => changed == unchanged,
            _ => false,
        }
    }
}

/// Whether the changed expression is invisible to every call the related
/// tests make (#8659): each test is a plain `#[test]` whose assertions are all
/// equality assertions over one bare call of `owner` with literal arguments,
/// and the owner folds to the same value at each call whether it holds
/// `after` (the current text) or `before`, while a small input grid does find
/// a call where the two differ (an equivalent rewrite is not reported). Such a test passes on the baseline
/// and on the change, so it cannot reveal the difference even though its
/// exact assertion shares the owner. Every other shape (a call outside an
/// assertion, a case table, a value that does not fold, a body where `after`
/// is not found exactly once) is `None` and keeps today's credit.
/// Why every related test failed to tell the changed expression from its
/// baseline. The honest gap statement differs between the two, so the caller
/// turns the reason into the matching infection summary (#8659, #10916).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum InvisibilityReason {
    /// Every equality assertion folds the owner to the same value at its
    /// asserted input on both versions: no asserted input reaches a
    /// difference.
    SameValueAtEveryAssertedInput,
    /// A relational assertion's comparison folds to the same truth value on
    /// both versions: the asserted inputs may evaluate differently, yet no
    /// assertion's outcome distinguishes them.
    RelationalTruthUnchanged,
}

pub(in crate::analysis) fn change_is_invisible_to_every_assertion(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    tests: &[&TestSummary],
) -> Option<InvisibilityReason> {
    let current = owner.body.as_str();
    if tests.is_empty() || before == after || current.matches(after).count() != 1 {
        return None;
    }
    let baseline = current.replacen(after, before, 1);
    // An owner whose whole body is one shared constructor around the changed
    // payload (`Ok(x * 2)` to `Ok(x * 3)`) returns equal values exactly when
    // the payloads are equal, so the equality reading folds the payloads
    // (#15414). Relational assertions keep the unpeeled bodies.
    let peeled = shared_constructor_payloads(current, &baseline);
    // #16400: a peeled boolean payload (`Some(x >= 0)` to `Some(x > 0)`) is
    // read like any other payload: equal payloads under the one shared
    // constructor are equal values. An unwrapped bare boolean result stays
    // unread below.
    // The rebuilt `-> bool` names no integer width, so the peeled payload's
    // intermediates are held to the parameters' one shared declared width;
    // without one the peeled boolean stays unread like a bare one.
    let bool_operand_range = peeled
        .as_ref()
        .and_then(|(current_payload, baseline_payload)| {
            let range = bool_payload_operand_range(current_payload)?;
            (bool_payload_operand_range(baseline_payload) == Some(range)).then_some(range)
        });
    let (current_value, baseline_value) =
        peeled.unwrap_or_else(|| (current.to_string(), baseline.clone()));
    // An equivalent rewrite (`x * 3` to `3 * x`) is invisible to every test
    // too, but "no input reaches a difference" would send the reader after a
    // test that cannot exist. The change must differ somewhere: a small input
    // grid has to find a call at which the two bodies fold to different values.
    // #15272: a method called on a record literal of its self type is read
    // through the receiver's fields, and a tuple tail per component.
    let (current_fold, baseline_fold) =
        OwnerFold::read(&current_value).zip(OwnerFold::read(&baseline_value))?;
    let (current_fold, baseline_fold) = (
        current_fold.with_operand_range(bool_operand_range),
        baseline_fold.with_operand_range(bool_operand_range),
    );
    if !versions_differ_on_small_inputs(&current_fold, &baseline_fold) {
        return None;
    }
    // A related test that never names the owner exercises it through no call
    // the fold could miss (a helper that calls it makes the owner have other
    // callers, which the caller checks), so it neither blocks nor supports
    // the reading; at least one test must name the owner.
    let naming_tests = tests
        .iter()
        .filter(|test| count_name_tokens(test.body.as_str(), &owner.name) > 0);
    naming_tests.clone().next()?;
    // A mixture of equality and relational assertions reads as relational:
    // "the same truth value on both versions" holds for every member, while
    // "no input reaches a difference" does not survive a relational
    // assertion that calls the owner at two different inputs.
    let mut relational_seen = false;
    let self_type = match &owner.impl_context {
        crate::analysis::facts::FunctionImplContext::Impl { self_type } => Some(self_type.as_str()),
        _ => None,
    };
    for test in naming_tests {
        if case_row_bindings(test).is_some()
            || test
                .let_bindings
                .iter()
                .any(|binding| binding.name == owner.name)
            || body_declares_same_name_fn(test, &owner.name)
            || test.assertions.is_empty()
        {
            return None;
        }
        // Every mention of the owner must be the one call an assertion folds:
        // a second call in the expected operand, or one outside an
        // assertion, may separate the versions at an input the fold never saw.
        // The call may sit in either operand, or in the `let` that binds the
        // operand, so the operands are resolved before the mentions are counted.
        // A relational assertion (`assert!(f(3) > f(1))`) passes on the
        // baseline exactly when its comparison folds the same way there, so
        // it is invisible when the comparison's truth value is unchanged.
        let mut relational_mentions = 0usize;
        let mut equality_assertions = Vec::new();
        for oracle in &test.assertions {
            match relational_assertion(&oracle.text, &owner.name) {
                Some(relational) => {
                    if !relational.truth_unchanged(current, &baseline) {
                        return None;
                    }
                    relational_seen = true;
                    relational_mentions += relational.owner_calls;
                }
                None => equality_assertions.push(oracle),
            }
        }
        let resolved: Vec<Vec<ResolvedOperand>> = equality_assertions
            .iter()
            .map(|oracle| invisibility_operands(&oracle.text, test.body.as_str()))
            .collect();
        // A `let` read by several assertions is one call in the body, so each
        // binding's initializer counts once however many assertions use it.
        let mut counted_bindings = std::collections::BTreeSet::new();
        let resolved_mentions: usize = resolved
            .iter()
            .flatten()
            .filter(|operand| match &operand.binding {
                Some(name) => counted_bindings.insert(name.clone()),
                None => true,
            })
            .map(|operand| count_name_tokens(&operand.text, &owner.name))
            .sum();
        if count_name_tokens(test.body.as_str(), &owner.name)
            != resolved_mentions + relational_mentions
        {
            return None;
        }
        let all_fold_equal = resolved.iter().all(|operands| {
            let mut holding = operands
                .iter()
                .map(|operand| operand.text.as_str())
                .filter(|operand| count_name_tokens(operand, &owner.name) > 0);
            let (Some(actual), None) = (holding.next(), holding.next()) else {
                return false;
            };
            if count_name_tokens(actual, &owner.name) != 1 {
                return false;
            }
            // Invisibility only: equal owner values at the literal arguments
            // give equal results through any one-argument wrapper
            // (`block_on(owner(..))`), so reading through it can only
            // withhold credit, never grant it.
            let read = match self_type.filter(|_| current_fold.has_receiver()) {
                Some(self_type) => literal_receiver_call(actual, self_type, &owner.name)
                    .map(|(receiver, arguments)| (Some(receiver), arguments)),
                None => owner_call_arguments(actual, &owner.name)
                    .or_else(|| wrapped_owner_call_arguments(actual, &owner.name))
                    .or_else(|| qualified_owner_call_arguments(actual, &owner.name))
                    .map(|arguments| (None, arguments)),
            };
            let Some((receiver, call_arguments)) = read else {
                return false;
            };
            let environment = BTreeMap::new();
            let mut values = Vec::with_capacity(call_arguments.len());
            for argument in &call_arguments {
                let Some(value) = fold_expression(argument, &environment) else {
                    return false;
                };
                values.push(value);
            }
            match (
                current_fold.at(receiver.as_ref(), &values),
                baseline_fold.at(receiver.as_ref(), &values),
            ) {
                // A bare boolean result stays unread here, as before; a
                // peeled boolean payload is read only under its parameters'
                // shared width guard (#16400).
                (Some(Folded::Scalar(Value::Bool(_))), _) if bool_operand_range.is_none() => false,
                (Some(changed), Some(unchanged)) => changed == unchanged,
                _ => false,
            }
        });
        if !all_fold_equal {
            return None;
        }
    }
    Some(if relational_seen {
        InvisibilityReason::RelationalTruthUnchanged
    } else {
        InvisibilityReason::SameValueAtEveryAssertedInput
    })
}

/// What the related tests' asserted inputs say about a changed range bound
/// (#14419). A range bound only changes the owner's result at inputs where
/// the old and new ranges yield different values (`0..n` and `0..=n` both
/// sum to 0 at `n = 0`), so a reachable call alone is no evidence that a test
/// reaches the change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum RangeChangeVisibility {
    /// An `assert_eq!`-family or bare boolean `assert!` assertion holds one
    /// bare owner call with literal arguments, and the owner folds to
    /// different values there on the baseline and the change. Carries the
    /// call text.
    ExactInputSeparates(String),
    /// Only a relational or `assert_ne!` assertion holds a call at which the
    /// two versions fold differently. Carries the call text.
    InexactInputSeparates(String),
    /// Every mention of the owner in every related test is an asserted call
    /// that folds to the same value on both versions. Carries one such call.
    EveryAssertedInputAgrees(String),
    /// Nothing above could be shown: a fold did not complete, a call shape
    /// is not read, or the owner is mentioned outside a read assertion.
    NotEstablished,
}

/// One asserted owner call, read against both versions. A separating call
/// carries its value on the current version.
enum CallReading {
    Separates(String, Value),
    Agrees(String),
    Unread,
}

impl CallReading {
    /// An exact assertion separates only when it pins the current value
    /// (`expected`): a literal neither version returns fails on both, and
    /// one only the old version returns fails now.
    fn pinned_to(self, expected: Option<Value>) -> Self {
        match self {
            Self::Separates(call, changed) if expected == Some(changed) => {
                Self::Separates(call, changed)
            }
            Self::Separates(..) => Self::Unread,
            reading => reading,
        }
    }
}

/// [`RangeChangeVisibility`] for the related `tests` of `owner`, whose body
/// holds `after` exactly once in place of `before`. When another function
/// calls the owner (`owner_has_other_callers`), a helper may feed it inputs
/// no test names, so "every asserted input agrees" is not claimed.
pub(in crate::analysis) fn range_change_visibility(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    tests: &[&TestSummary],
    owner_has_other_callers: bool,
) -> RangeChangeVisibility {
    let current = owner.body.as_str();
    if before == after || current.matches(after).count() != 1 {
        return RangeChangeVisibility::NotEstablished;
    }
    let baseline = current.replacen(after, before, 1);
    owner_change_visibility(owner, &baseline, tests, owner_has_other_callers)
}

/// [`range_change_visibility`] for an owner whose whole base-side text is
/// `baseline` (#14815: the unary-tail reading establishes it from the diff rather
/// than locating changed text in the body). The answer reads the owner's
/// current body against `baseline` at the related tests' asserted literal
/// calls; nothing here depends on what changed between them.
pub(in crate::analysis) fn owner_change_visibility(
    owner: &FunctionSummary,
    baseline: &str,
    tests: &[&TestSummary],
    owner_has_other_callers: bool,
) -> RangeChangeVisibility {
    let current = owner.body.as_str();
    if current == baseline {
        return RangeChangeVisibility::NotEstablished;
    }
    // #15272: a method owner is read through its receiver's fields when the
    // test calls it on a record literal of its self type; a tuple tail is
    // read per component. Either version unread leaves every call unread.
    let folds = OwnerFold::read(current).zip(OwnerFold::read(baseline));
    let self_type = match &owner.impl_context {
        crate::analysis::facts::FunctionImplContext::Impl { self_type } => Some(self_type.as_str()),
        _ => None,
    };
    let read_call = |operand: &str| -> CallReading {
        let read = || {
            if count_name_tokens(operand, &owner.name) != 1 {
                return None;
            }
            let (current_fold, baseline_fold) = folds.as_ref()?;
            // Only the bare call, or the same call awaited: a wrapper
            // (`is_positive(owner(3))`) may map both results to one value,
            // so it never grants credit here.
            let trimmed = operand.trim();
            let called = trimmed.strip_suffix(".await").unwrap_or(trimmed);
            let (receiver, arguments) = match self_type.filter(|_| current_fold.has_receiver()) {
                Some(self_type) => {
                    let (receiver, arguments) =
                        literal_receiver_call(called, self_type, &owner.name)?;
                    (Some(receiver), arguments)
                }
                None => (None, owner_call_arguments(called, &owner.name)?),
            };
            let environment = BTreeMap::new();
            let mut values = Vec::with_capacity(arguments.len());
            for argument in &arguments {
                values.push(fold_expression(argument, &environment)?);
            }
            let changed = current_fold.at(receiver.as_ref(), &values)?;
            let unchanged = baseline_fold.at(receiver.as_ref(), &values)?;
            let call = operand.trim().to_string();
            Some(if changed == unchanged {
                CallReading::Agrees(call)
            } else {
                // Only a bare call's scalar is read as separating. A
                // receiver call or a tuple that differs stays unread, so the
                // #15272 readings grant nothing.
                match (changed, &receiver) {
                    (Folded::Scalar(changed), None) => CallReading::Separates(call, changed),
                    _ => return None,
                }
            })
        };
        read().unwrap_or(CallReading::Unread)
    };
    let mut inexact = None;
    let mut agreeing = None;
    let mut every_mention_agrees = true;
    for test in tests {
        let mentions = count_name_tokens(test.body.as_str(), &owner.name);
        if mentions == 0 {
            continue;
        }
        // A case table, a shadowing binding or a same-name local fn makes the
        // written call name something the fold does not evaluate. An
        // ignored test never runs, so its assertions notice nothing; a
        // `should_panic` test can pass on the old version by panicking
        // later, so a pinned assertion does not decide its outcome.
        if case_row_bindings(test).is_some()
            || crate::analysis::classify::is_ignored(test)
            || super::is_should_panic(test)
            || test
                .let_bindings
                .iter()
                .any(|binding| binding.name == owner.name)
            || body_declares_same_name_fn(test, &owner.name)
            || body_imports_same_name(test, &owner.name)
        {
            every_mention_agrees = false;
            continue;
        }
        // An assertion in a literal-false block, an uncalled closure or
        // after a `return` stays in `assertions` for execution admission
        // to refuse; it never runs, so it reads nothing here. A line with
        // any dead code (`return; assert_eq!(..)`) reads nothing too, and an
        // unbalanced body reads nothing at all.
        let unreached = crate::analysis::extract::lines_touching_unreached(test.body.as_str())
            .zip(deferred_lines(test))
            .map(|(mut unreached, deferred)| {
                unreached.extend(deferred);
                unreached
            });
        let mut agreed_mentions = 0usize;
        let mut note = |reading: CallReading, exact: bool| -> Option<String> {
            match reading {
                CallReading::Separates(call, _) if exact => return Some(call),
                CallReading::Separates(call, _) => {
                    inexact.get_or_insert(call);
                    every_mention_agrees = false;
                }
                CallReading::Agrees(call) => {
                    agreed_mentions += 1;
                    agreeing.get_or_insert(call);
                }
                CallReading::Unread => every_mention_agrees = false,
            }
            None
        };
        for oracle in &test.assertions {
            if oracle
                .line
                .checked_sub(test.start_line)
                .zip(unreached.as_ref())
                .is_none_or(|(offset, unreached)| unreached.contains(&offset))
            {
                note(CallReading::Unread, false);
                continue;
            }
            if let Some(relational) = relational_assertion(&oracle.text, &owner.name) {
                for side in [&relational.left, &relational.right] {
                    if count_name_tokens(side, &owner.name) > 0 {
                        note(read_call(side), false);
                    }
                }
                continue;
            }
            if let Some((asserts_inequality, _)) = equality_assertion_shape(&oracle.text) {
                let operands = assertion_operands(&oracle.text, test.body.as_str());
                let owner_mentions: usize = operands
                    .iter()
                    .map(|operand| count_name_tokens(&operand.text, &owner.name))
                    .sum();
                if owner_mentions > 1 {
                    // `assert_eq!(owner(5), owner(5))` changes on both sides
                    // at once; it pins nothing about either version.
                    note(CallReading::Unread, false);
                    continue;
                }
                // The other side must pin a constant: a helper or binding
                // (`reference(4)` calling the owner) can move in lockstep
                // with the owner call and hold on both versions. A `let`
                // operand counts only when its name appears nowhere but the
                // binding and this assertion (`expected |= owner(4)` or a
                // destructuring assignment would rewrite it).
                if operands.iter().any(|operand| {
                    (count_name_tokens(&operand.text, &owner.name) == 0
                        && !is_pinned_literal(&operand.text))
                        || operand
                            .binding
                            .as_ref()
                            .is_some_and(|name| count_name_tokens(test.body.as_str(), name) != 2)
                }) {
                    note(CallReading::Unread, false);
                    continue;
                }
                let expected = operands
                    .iter()
                    .filter(|operand| count_name_tokens(&operand.text, &owner.name) == 0)
                    .find_map(|operand| literal_value(&operand.text));
                for operand in operands {
                    if count_name_tokens(&operand.text, &owner.name) == 0 {
                        continue;
                    }
                    let reading = read_call(&operand.text);
                    let reading = if asserts_inequality {
                        reading
                    } else {
                        reading.pinned_to(expected)
                    };
                    if let Some(call) = note(reading, !asserts_inequality) {
                        return RangeChangeVisibility::ExactInputSeparates(call);
                    }
                }
                continue;
            }
            // `assert!(owner(..))` or `assert!(!owner(..))` pins a boolean
            // result exactly.
            if let Some((condition, negated)) = boolean_assertion_call(&oracle.text)
                && count_name_tokens(&condition, &owner.name) > 0
                && let Some(call) = note(
                    read_call(&condition).pinned_to(Some(Value::Bool(!negated))),
                    true,
                )
            {
                return RangeChangeVisibility::ExactInputSeparates(call);
            }
        }
        // A mention outside the read assertions (a `let` read twice, a call
        // in a loop, a helper argument) may run at an input the fold never
        // saw.
        if agreed_mentions != mentions {
            every_mention_agrees = false;
        }
    }
    match (inexact, agreeing) {
        (Some(call), _) => RangeChangeVisibility::InexactInputSeparates(call),
        // An equivalent rewrite (`(1..n).sum()` to `(0..n).sum()`) agrees
        // at every input, so "no test input reaches the change" would send
        // the reader after a test that cannot exist.
        (None, Some(call))
            if every_mention_agrees
                && !owner_has_other_callers
                && folds.as_ref().is_some_and(|(current, baseline)| {
                    versions_differ_on_small_inputs(current, baseline)
                }) =>
        {
            RangeChangeVisibility::EveryAssertedInputAgrees(call)
        }
        _ => RangeChangeVisibility::NotEstablished,
    }
}

/// #14815: one owner call that separates the current owner from `baseline`
/// when every mention of the owner in every related test that names it is a
/// bare call with literal arguments at which the two fold to different
/// values; `None` otherwise. Whatever such a test does with the results, each
/// result it computes differs between the versions, so the inputs reach the
/// change even where no assertion pins them (`let _ = owner(5);`). A test
/// that rebinds the owner's name, a case table, another caller that may feed
/// the owner other inputs, or any argument the fold cannot read gives `None`.
pub(in crate::analysis) fn every_owner_call_separates(
    owner: &FunctionSummary,
    baseline: &str,
    tests: &[&TestSummary],
    owner_has_other_callers: bool,
) -> Option<String> {
    let current = owner.body.as_str();
    if owner_has_other_callers || current == baseline || owner.name.is_empty() {
        return None;
    }
    let mut first = None;
    for test in tests {
        let body = test.body.as_str();
        let mentions = count_name_tokens(body, &owner.name);
        if mentions == 0 {
            continue;
        }
        // As in `owner_change_visibility`: an ignored test never runs, so its
        // calls reach nothing, and a `should_panic` test passes on either
        // version by panicking, so neither supplies a reaching call.
        if crate::analysis::classify::is_ignored(test) || super::is_should_panic(test) {
            continue;
        }
        if case_row_bindings(test).is_some()
            || test
                .let_bindings
                .iter()
                .any(|binding| binding.name == owner.name)
            || body_declares_same_name_fn(test, &owner.name)
            || body_imports_same_name(test, &owner.name)
        {
            return None;
        }
        let masked = crate::analysis::extract::mask_comments_and_strings(body);
        if masked.len() != body.len() {
            return None;
        }
        // A call in an uncalled closure or fn, a loop, a branch, an unpolled
        // `async` block, or after a `return` may never run, so it does not
        // show the input reached the owner (#14961 review). An unbalanced or
        // unparsed body reads nothing.
        // An attribute in the body can gate a statement or hide a dead one
        // from the reach scan (`return;` then `#[allow(..)] let _ = f(5);`).
        if masked.contains('#') {
            return None;
        }
        let unreached = crate::analysis::extract::lines_touching_unreached(body)?;
        let deferred = deferred_lines(test)?;
        let unevaluated = unevaluated_spans(test, &masked)?;
        let mut separating = 0usize;
        for (start, _) in masked.match_indices(owner.name.as_str()) {
            let end = start + owner.name.len();
            let bytes = masked.as_bytes();
            let ident = |at: usize| bytes.get(at).is_some_and(|byte| is_ident_byte(*byte));
            if (start > 0 && ident(start - 1)) || ident(end) {
                continue;
            }
            let line = masked[..start]
                .bytes()
                .filter(|byte| *byte == b'\n')
                .count();
            if unreached.contains(&line)
                || deferred.contains(&line)
                || unevaluated.iter().any(|span| span.contains(&start))
            {
                return None;
            }
            // A method receiver or a qualified path names another entity.
            let before = masked[..start].trim_end();
            if before.ends_with('.') || before.ends_with("::") || bytes.get(end) != Some(&b'(') {
                return None;
            }
            let inside = super::delimited_contents_at(&masked, end)?;
            let environment = BTreeMap::new();
            let mut values = Vec::new();
            for argument in super::split_top_level_commas(&inside) {
                values.push(fold_expression(&argument, &environment)?);
            }
            let changed = fold_function_value(current, &values)?;
            let unchanged = fold_function_value(baseline, &values)?;
            if changed == unchanged {
                return None;
            }
            separating += 1;
            first.get_or_insert_with(|| format!("{}({inside})", owner.name));
        }
        if separating != mentions {
            return None;
        }
    }
    first
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// An operand that names one constant no owner change can move: an integer
/// literal expression, `true`/`false`, a plain string literal, or a tuple of
/// those (#15272: `(5, true)`).
fn is_pinned_literal(text: &str) -> bool {
    let text = text.trim();
    if let Some(inner) = text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let masked = crate::analysis::extract::mask_comments_and_strings(inner);
        let parts = super::split_top_level_commas(inner);
        // The parentheses must be one pair around the whole operand, and no
        // string may hide a comma the split would read.
        if masked == inner
            && parts.len() > 1
            && matching_paren_closes_at_end(text)
            && parts.iter().all(|part| is_pinned_literal(part))
        {
            return true;
        }
    }
    matches!(text, "true" | "false")
        || fold_expression(text, &BTreeMap::new()).is_some()
        || text
            .strip_prefix('"')
            .and_then(|rest| rest.strip_suffix('"'))
            .is_some_and(|inner| !inner.contains(['"', '\\']))
}

/// Whether the `(` that opens `text` is closed by its last byte.
fn matching_paren_closes_at_end(text: &str) -> bool {
    let mut depth = 0i32;
    for (offset, byte) in text.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return offset + 1 == text.len();
                }
            }
            _ => {}
        }
    }
    false
}

/// The folded value of a pinned literal operand; `None` for a string
/// literal, which the integer fold never produces.
fn literal_value(text: &str) -> Option<Value> {
    match text.trim() {
        "true" => Some(Value::Bool(true)),
        "false" => Some(Value::Bool(false)),
        text => fold_expression(text, &BTreeMap::new()).map(Value::Int),
    }
}

/// The condition of `assert!(cond)` or `debug_assert!(cond)` (an optional
/// message aside) with one leading `!` removed, and whether it was removed;
/// `None` for any other macro.
fn boolean_assertion_call(oracle_text: &str) -> Option<(String, bool)> {
    let trimmed = oracle_text.trim_start();
    let body = trimmed
        .strip_prefix("assert!")
        .or_else(|| trimmed.strip_prefix("debug_assert!"))?
        .trim_start();
    let inside = super::delimited_contents_at(body, body.find(['(', '['])?)?;
    let condition = super::split_top_level_commas(&inside).into_iter().next()?;
    let condition = condition.trim();
    Some(match condition.strip_prefix('!') {
        Some(inner) => (inner.trim().to_string(), true),
        None => (condition.to_string(), false),
    })
}

/// An `assert!(left OP right)` whose comparison is `<`, `<=`, `>` , `>=` or
/// `!=` and whose sides are each an integer literal expression or one bare
/// call of the owner with literal arguments.
struct RelationalAssertion {
    operator: &'static str,
    left: String,
    right: String,
    owner_name: String,
    owner_calls: usize,
}

fn relational_assertion(oracle_text: &str, owner_name: &str) -> Option<RelationalAssertion> {
    let trimmed = oracle_text.trim_start();
    let body = trimmed
        .strip_prefix("assert!")
        .or_else(|| trimmed.strip_prefix("debug_assert!"))?
        .trim_start();
    let inside = super::delimited_contents_at(body, body.find(['(', '['])?)?;
    let condition = super::split_top_level_commas(&inside).into_iter().next()?;
    let bytes = condition.as_bytes();
    let mut depth = 0i32;
    let mut found = None;
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'"' | b'\'' | b'&' | b'|' | b'!' if depth == 0 => {
                if byte == b'!' && bytes.get(at + 1) == Some(&b'=') {
                    if found.replace((at, "!=")).is_some() {
                        return None;
                    }
                    at += 1;
                } else {
                    return None;
                }
            }
            b'=' if depth == 0 => {
                // `==` is the equality family; a lone `=` is not an assertion.
                return None;
            }
            b'<' | b'>' if depth == 0 => {
                let two = bytes.get(at + 1) == Some(&b'=');
                let operator = match (byte, two) {
                    (b'<', true) => "<=",
                    (b'<', false) => "<",
                    (b'>', true) => ">=",
                    _ => ">",
                };
                if found.replace((at, operator)).is_some() {
                    return None;
                }
                at += usize::from(two);
            }
            _ => {}
        }
        at += 1;
    }
    let (index, operator) = found?;
    let width = operator.len();
    let left = condition[..index].trim().to_string();
    let right = condition[index + width..].trim().to_string();
    let calls = count_name_tokens(&left, owner_name) + count_name_tokens(&right, owner_name);
    if calls == 0 || left.is_empty() || right.is_empty() {
        return None;
    }
    Some(RelationalAssertion {
        operator,
        left,
        right,
        owner_name: owner_name.to_string(),
        owner_calls: calls,
    })
}

impl RelationalAssertion {
    fn side(&self, text: &str, body: &str) -> Option<i128> {
        let environment = BTreeMap::new();
        match count_name_tokens(text, &self.owner_name) {
            0 => fold_expression(text, &environment),
            1 => {
                let arguments = owner_call_arguments(text, &self.owner_name)?;
                let mut values = Vec::with_capacity(arguments.len());
                for argument in &arguments {
                    values.push(fold_expression(argument, &environment)?);
                }
                fold_function_text(body, &values)
            }
            _ => None,
        }
    }

    fn holds(&self, body: &str) -> Option<bool> {
        let left = self.side(&self.left, body)?;
        let right = self.side(&self.right, body)?;
        Some(match self.operator {
            "<" => left < right,
            "<=" => left <= right,
            ">" => left > right,
            ">=" => left >= right,
            _ => left != right,
        })
    }

    /// Only a completed fold on both versions that gives the same truth
    /// value counts; anything unfolded keeps today's credit.
    fn truth_unchanged(&self, current: &str, baseline: &str) -> bool {
        matches!(
            (self.holds(current), self.holds(baseline)),
            (Some(changed), Some(unchanged)) if changed == unchanged
        )
    }
}

/// The compared operands of an equality assertion (either order, or the two
/// sides of `assert!(a == b)`), each bare identifier replaced by the one
/// `let` initializer that binds it in `test_body`. Empty when the assertion
/// is not an equality shape.
fn assertion_operands(oracle_text: &str, test_body: &str) -> Vec<ResolvedOperand> {
    let operands: Vec<String> = match equality_assertion_shape(oracle_text) {
        Some((_, arguments)) => arguments.into_iter().take(2).collect(),
        None => crate::analysis::classify::equality_condition_operands(oracle_text)
            .map(Vec::from)
            .unwrap_or_default(),
    };
    resolve_operands(operands, oracle_text, test_body)
}

/// Each operand with a bare identifier replaced by the one `let` initializer
/// that binds it in `test_body` (see [`assertion_operands`]).
fn resolve_operands(
    operands: Vec<String>,
    oracle_text: &str,
    test_body: &str,
) -> Vec<ResolvedOperand> {
    operands
        .into_iter()
        .map(|operand| {
            let name = operand.trim().to_string();
            match let_initializer(test_body, &name, oracle_text) {
                Some(text) => ResolvedOperand {
                    text,
                    binding: Some(name),
                },
                None => ResolvedOperand {
                    text: operand,
                    binding: None,
                },
            }
        })
        .collect()
}

/// [`assertion_operands`], plus the scrutinee and pinned value of a literal
/// `matches!` assertion (#15414). Invisibility only: `matches!(owner(0),
/// Ok(0))` passes on both versions when the owner folds to the same value
/// there, so reading it can only withhold credit; the credit-granting callers
/// of [`assertion_operands`] keep their equality-only reading.
fn invisibility_operands(oracle_text: &str, test_body: &str) -> Vec<ResolvedOperand> {
    let operands = assertion_operands(oracle_text, test_body);
    if !operands.is_empty() {
        return operands;
    }
    crate::analysis::classify::literal_matches_assertion_operands(oracle_text)
        .map(|pair| resolve_operands(Vec::from(pair), oracle_text, test_body))
        .unwrap_or_default()
}

/// The body texts with one shared one-argument constructor (`Ok`, `Some` or
/// `Err`) peeled off when each owner body is exactly that constructor around
/// its tail payload and nothing else, rebuilt as a function of the same
/// parameters returning the payload. Equal payloads give equal values, and
/// a different constructor on either side (`Ok(x)` to `Err(x)`) or any
/// statement, generic or receiver refuses, so a peeled fold can only say two
/// values are equal when the real ones are (#15414). The rebuilt function
/// returns the payload's declared type, so an integer payload keeps its
/// return-width guard; a return type that does not spell it (an alias)
/// refuses. A `bool` payload names no width: its caller guards it with
/// [`bool_payload_operand_range`] or leaves it unread (#16400).
fn shared_constructor_payloads(current: &str, baseline: &str) -> Option<(String, String)> {
    let (current_constructor, current_payload) = constructor_payload_function(current)?;
    let (baseline_constructor, baseline_payload) = constructor_payload_function(baseline)?;
    (current_constructor == baseline_constructor).then_some((current_payload, baseline_payload))
}

/// The one declared integer width every parameter of a rebuilt `-> bool`
/// payload function shares, which its intermediates must fit (#16400). A
/// non-`bool` return, no parameter, a parameter of no recognized integer
/// width, or parameters of two widths is `None`: no single width then bounds
/// the arithmetic, and the peeled boolean stays unread.
fn bool_payload_operand_range(function_text: &str) -> Option<(i128, i128)> {
    let parse = parse_clean_source_file(function_text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let return_type = function.ret_type()?.ty()?.syntax().text().to_string();
    if return_type.trim() != "bool" {
        return None;
    }
    let mut shared = None;
    for param in function.param_list()?.params() {
        let width = declared_integer_range(&param.ty()?.syntax().text().to_string())?;
        if shared.is_some_and(|range| range != width) {
            return None;
        }
        shared = Some(width);
    }
    shared
}

/// One function text's constructor name and its payload-returning rewrite;
/// see [`shared_constructor_payloads`].
fn constructor_payload_function(body: &str) -> Option<(String, String)> {
    let parse = parse_clean_source_file(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    if function.generic_param_list().is_some() {
        return None;
    }
    let param_list = function.param_list()?;
    if param_list.self_param().is_some() {
        return None;
    }
    let block = function.body()?;
    let statements = block.stmt_list()?;
    if statements.statements().next().is_some() {
        return None;
    }
    let ast::Expr::CallExpr(call) = statements.tail_expr()? else {
        return None;
    };
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let constructor = callee.syntax().text().to_string();
    if !matches!(constructor.as_str(), "Ok" | "Some" | "Err") {
        return None;
    }
    let mut arguments = call.arg_list()?.args();
    let (Some(payload), None) = (arguments.next(), arguments.next()) else {
        return None;
    };
    let name = function.name()?;
    // Keep the payload's declared type so the fold still refuses a result
    // outside that integer width.
    let payload_type = function
        .ret_type()
        .and_then(|ret| ret.ty())
        .and_then(|ty| match ty {
            ast::Type::PathType(path) => path.path()?.segment(),
            _ => None,
        })
        .and_then(|segment| {
            let wrapper = segment.name_ref()?.text().to_string();
            // `Ok` carries `T` and `Err` carries `E` of `Result<T, E>`;
            // `Some` carries `T` of `Option<T>`.
            let position = match (wrapper.as_str(), constructor.as_str()) {
                ("Result", "Ok") | ("Option", "Some") => 0,
                ("Result", "Err") => 1,
                _ => return None,
            };
            match segment.generic_arg_list()?.generic_args().nth(position)? {
                ast::GenericArg::TypeArg(arg) => Some(arg.ty()?.syntax().text().to_string()),
                _ => None,
            }
        });
    // An alias (`-> Fee`) or any return type whose payload type is not
    // spelled refuses the peel: folding without the payload's width could
    // call a baseline that overflows equal to a current version that does not.
    let return_type = format!(" -> {}", payload_type?);
    Some((
        constructor,
        format!(
            "fn {}{}{} {{\n    {}\n}}\n",
            name.text(),
            param_list.syntax().text(),
            return_type,
            payload.syntax().text()
        ),
    ))
}

/// A compared operand after `let` resolution; `binding` names the `let` it
/// was read through so a shared binding is counted once.
struct ResolvedOperand {
    text: String,
    binding: Option<String>,
}

/// The initializer of the `let [mut] name = init;` in `body` that binds the
/// `name` the assertion reads.
///
/// When `assertion` occurs once in `body`, that is the last plain `let` of
/// `name` before it whose block is still open there, so a later rebind
/// (`let got = owner(1); let got = owner(2); assert_eq!(got, ..)`) resolves to
/// the call the assertion actually pins and a rebind inside a closed nested
/// block does not (#14569). An initializer that reads `name` itself
/// (`let got = got.unwrap();`) is not resolved. Without a single anchor, only
/// a sole plain binding resolves, as before.
fn let_initializer(body: &str, name: &str, assertion: &str) -> Option<String> {
    if name.is_empty()
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return None;
    }
    // A later `name = ..`, `name += ..` or `&mut name` changes the compared
    // value after the initializer, so the initializer alone is not it.
    let mutated = body.match_indices(name).any(|(at, _)| {
        let before = body[..at].chars().next_back();
        let after = body[at + name.len()..].trim_start();
        let whole = !before.is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            && !after.starts_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '_');
        whole
            && (body[..at].trim_end().ends_with("&mut")
                || (after.starts_with('=')
                    && !after.starts_with("==")
                    && !body[..at].trim_end().ends_with("let")
                    && !body[..at].trim_end().ends_with("mut"))
                || after.starts_with("+=")
                || after.starts_with("-=")
                || after.starts_with("*=")
                || after.starts_with("/=")
                || after.starts_with("%=")
                || after.starts_with("|=")
                || after.starts_with("&=")
                || after.starts_with("^=")
                || after.starts_with("<<=")
                || after.starts_with(">>="))
    });
    if mutated {
        return None;
    }
    let anchor = single_occurrence(body, assertion.trim());
    // Braces inside comments, strings and char literals (`'{'`, `// }`) do
    // not open or close a block; the mask keeps byte offsets.
    let masked = anchor.map(|_| crate::analysis::mask_comments_and_strings(body));
    let mut found = None;
    let mut reaching = None;
    // With an anchor, a `let` inside a comment or string is not a binding
    // (`// let got = owner(2);`), so candidates come from the masked body;
    // the initializer text is still read from `body` at the same offsets.
    let scan = masked.as_deref().unwrap_or(body);
    for (at, _) in scan.match_indices("let ") {
        if body[..at]
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        {
            continue;
        }
        let rest = body[at + 4..].trim_start();
        let rest = rest.strip_prefix("mut ").map_or(rest, str::trim_start);
        // A non-plain pattern (`let (got,) = ..`, `if let Some(got) = ..`)
        // binds `name` to a different value, so an earlier plain initializer
        // is stale (#14496 review).
        if let_pattern_binds_name(rest, name) {
            return None;
        }
        let Some(after) = rest.strip_prefix(name) else {
            continue;
        };
        // A type annotation (`let name: u32 = ..`) binds the same value.
        let after = after.trim_start();
        let after = match after.strip_prefix(':') {
            Some(annotated) => match annotated.find(['=', ';']) {
                Some(at) if annotated[at..].starts_with('=') => &annotated[at..],
                _ => continue,
            },
            None => after,
        };
        let Some(init) = after.strip_prefix('=') else {
            continue;
        };
        let end = init.find(';')?;
        let initializer = init[..end].trim().to_string();
        match anchor {
            Some(anchor) => {
                if at < anchor
                    && masked
                        .as_deref()
                        .and_then(|masked| masked.get(at..anchor))
                        .is_some_and(block_stays_open)
                {
                    reaching = Some(initializer);
                }
            }
            // Without an anchor, a second plain binding is ambiguous.
            None => {
                if found.replace(initializer).is_some() {
                    return None;
                }
            }
        }
    }
    match anchor {
        Some(_) => reaching.filter(|initializer| count_name_tokens(initializer, name) == 0),
        None => found,
    }
}

/// The byte offset of the only occurrence of `needle` in `haystack`.
fn single_occurrence(haystack: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    let mut occurrences = haystack.match_indices(needle).map(|(at, _)| at);
    let first = occurrences.next()?;
    occurrences.next().is_none().then_some(first)
}

/// Whether the block open at the start of `text` is still open at its end:
/// no `}` closes it. `text` is already masked, so every brace is code. A
/// `let` in a nested block that ends before the assertion does not bind what
/// it reads.
fn block_stays_open(text: &str) -> bool {
    let mut depth = 0i64;
    for ch in text.chars() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

/// Whether a `let` pattern other than the plain `[mut] name[: type]` form
/// binds `name`. `rest` is the text after `let `, past an optional `mut `.
/// The pattern ends at the first top-level `=` or `;`.
fn let_pattern_binds_name(rest: &str, name: &str) -> bool {
    let plain = rest.strip_prefix(name).is_some_and(|after| {
        let after = after.trim_start();
        after.starts_with('=') || after.starts_with(':')
    });
    if plain {
        return false;
    }
    let mut depth = 0usize;
    let mut end = rest.len();
    for (at, ch) in rest.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '=' | ';' if depth == 0 => {
                end = at;
                break;
            }
            _ => {}
        }
    }
    count_name_tokens(&rest[..end], name) > 0
}

/// How many whole-identifier occurrences of `name` the `text` holds.
fn count_name_tokens(text: &str, name: &str) -> usize {
    text.split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
        .filter(|token| *token == name)
        .count()
}

/// Whether `current` and `baseline` fold to different values at some call
/// over a grid of integer arguments (every parameter takes each of
/// [`SEPARATION_SMALL_GRID`]; a single parameter also takes the wider
/// [`SEPARATION_WIDE_GRID`], so a change a divisor or a saturation hides below
/// the small values still counts as a real difference). More than
/// [`SEPARATION_MAX_PARAMETERS`] parameters are not searched.
fn versions_differ_on_small_inputs(current: &OwnerFold, baseline: &OwnerFold) -> bool {
    const SEPARATION_SMALL_GRID: [i128; 8] = [0, 1, 2, 3, 5, 6, 7, 10];
    const SEPARATION_WIDE_GRID: [i128; 16] = [
        0, 1, 2, 3, 5, 6, 7, 10, 16, 31, 64, 100, 255, 1000, 4096, 65536,
    ];
    const SEPARATION_MAX_PARAMETERS: usize = 3;
    // #15272: a receiver field either version reads is an input like a
    // parameter. The fields lead, in sorted order, and the owner's own
    // parameters follow.
    let fields: Vec<&String> = current
        .receiver_fields()
        .iter()
        .chain(baseline.receiver_fields())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let has_receiver = current.has_receiver();
    let parameters = fields.len() + current.parameters();
    if parameters == 0
        || parameters > SEPARATION_MAX_PARAMETERS
        || has_receiver != baseline.has_receiver()
    {
        return false;
    }
    let grid: &[i128] = if parameters == 1 {
        &SEPARATION_WIDE_GRID
    } else {
        &SEPARATION_SMALL_GRID
    };
    let mut arguments = vec![grid[0]; parameters];
    let mut counters = vec![0usize; parameters];
    loop {
        for (argument, counter) in arguments.iter_mut().zip(&counters) {
            *argument = grid[*counter];
        }
        let (field_values, own_arguments) = arguments.split_at(fields.len());
        let receiver: Option<BTreeMap<String, i128>> = has_receiver.then(|| {
            fields
                .iter()
                .map(|field| (*field).clone())
                .zip(field_values.iter().copied())
                .collect()
        });
        if let (Some(changed), Some(unchanged)) = (
            current.at(receiver.as_ref(), own_arguments),
            baseline.at(receiver.as_ref(), own_arguments),
        ) && changed != unchanged
        {
            return true;
        }
        // Advance the odometer.
        let mut position = 0;
        loop {
            let Some(counter) = counters.get_mut(position) else {
                return false;
            };
            *counter += 1;
            if *counter < grid.len() {
                break;
            }
            *counter = 0;
            position += 1;
        }
    }
}

/// The one-line disclosure a receipt carries when the oracle is downgraded.
pub(super) fn contradiction_summary(expected: &str, evaluated: i128) -> String {
    format!("{CONTRADICTION_DISCLOSURE} (asserts {expected}, owner folds to {evaluated})")
}

/// Whether the owner's name in `test`'s body is not the owner as a value for
/// `oracle_text`: a `let` binding of the name (a local shadow the bare-name
/// fold cannot see through, #6701 review), or — scoped to the assertion's own
/// position — a same-name `fn` block or an import the shared call-identity
/// resolver reads as another definition (RIPR-SPEC-0240, #10162 review). The
/// per-assertion item reading lives in
/// [`crate::analysis::classify::indirect_owner::oracle_owner_call_is_shadowed`];
/// a body the shared parser refuses proves no item there, so only the `let`
/// answer stands.
pub(super) fn bare_owner_call_is_shadowed(
    test: &crate::analysis::facts::TestFact,
    owner: &FunctionSummary,
    oracle_text: &str,
    index: &RustIndex,
) -> bool {
    if owner.name.is_empty() {
        return false;
    }
    if test
        .let_bindings
        .iter()
        .any(|binding| binding.name == owner.name)
    {
        return true;
    }
    oracle_owner_call_is_shadowed(test.body.as_str(), oracle_text, owner, test, index) == Some(true)
}

/// #14538: zero-based line offsets of `test.body` inside code that may run
/// zero times or not at all: a nested `fn` or `macro_rules!`, a closure, an
/// `async` block, an `if` or `match`, a `for`, `while` or `loop` body, the
/// lines of a `let`-`else` block (its first line only when a statement starts
/// there), or a `#[cfg]`-gated
/// statement (`for _ in 0..0 { .. }`, an unpolled
/// `async { .. }`, an uncalled `fn check() { .. }`). An assertion there does
/// not show that its input ran, so it supplies no separating input. `None`
/// when the body does not parse.
fn deferred_lines(test: &TestSummary) -> Option<std::collections::BTreeSet<usize>> {
    let body = test.body.as_str();
    let parse = crate::analysis::syntax::parse_clean_source_file_memoized(body)?;
    let root = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let line_of = |offset: usize| {
        body.get(..offset)
            .map_or(0, |head| head.bytes().filter(|byte| *byte == b'\n').count())
    };
    let mut lines = std::collections::BTreeSet::new();
    for node in root.syntax().descendants() {
        let deferred = (ast::Fn::can_cast(node.kind()) && node != *root.syntax())
            || ast::ClosureExpr::can_cast(node.kind())
            || ast::BlockExpr::cast(node.clone())
                .is_some_and(|block| block.async_token().is_some())
            || ast::ForExpr::can_cast(node.kind())
            || ast::WhileExpr::can_cast(node.kind())
            || ast::LoopExpr::can_cast(node.kind())
            || ast::IfExpr::can_cast(node.kind())
            || ast::MatchExpr::can_cast(node.kind())
            || ast::MacroRules::can_cast(node.kind())
            || (node != *root.syntax()
                && node.children().any(|child| {
                    ast::Attr::cast(child).is_some_and(|attr| {
                        matches!(attr.simple_name().as_deref(), Some("cfg" | "cfg_attr"))
                    })
                }));
        if deferred {
            let range = node.text_range();
            lines.extend(line_of(usize::from(range.start()))..=line_of(usize::from(range.end())));
        }
        // The `else` block of a `let`-`else` runs only when the pattern does
        // not match (#14968 review). Its first line also holds the
        // initializer, which always runs, so only the lines after it are
        // deferred here; `unevaluated_spans` refuses the block by byte span.
        if let Some(block) = ast::LetElse::cast(node).and_then(|let_else| let_else.block_expr()) {
            let range = block.syntax().text_range();
            let first = line_of(usize::from(range.start()));
            // A statement that starts on the `else {` line (a one-line block)
            // shares that line with the initializer; refuse it too.
            let shares_first_line = block.stmt_list().is_some_and(|list| {
                list.statements()
                    .map(|stmt| stmt.syntax().text_range().start())
                    .chain(
                        list.tail_expr()
                            .map(|tail| tail.syntax().text_range().start()),
                    )
                    .any(|start| line_of(usize::from(start)) == first)
            });
            let from = if shares_first_line { first } else { first + 1 };
            lines.extend(from..=line_of(usize::from(range.end())));
        }
    }
    Some(lines)
}

/// #14968: byte spans of `test.body` where an owner call may not run or is
/// not a call at all, so it does not show the input reached the owner:
///
/// - the right operand of `&&` or `||`, unless the left operand is the
///   literal that always evaluates it (`true &&`, `false ||`);
/// - the input of a macro other than `vec!`, `dbg!`, the `assert*` /
///   `debug_assert*` family and the `format!` / `print!` / `write!` family
///   (`stringify!(f(5))` is token text);
/// - the `else` block of a `let`-`else`, which runs only on a mismatch;
/// - the message arguments of an assertion macro past its evaluated
///   operands, which are formatted only when the assertion fails
///   (`assert!(true, "{}", f(5))`);
/// - the whole input of one of those evaluating macros when its token text
///   holds anything the parser does not read inside a macro input and that
///   may skip a call: `&&`, `|` (`||`, a closure), `?`, a nested macro, or a
///   control-flow or `async` keyword. This refuses some calls that do run
///   (`assert!(true && f(5) == 5)`); refusing keeps the reading fail-closed.
///
/// `masked` is `test.body` with comments and strings masked, byte for byte.
/// `None` when the body does not parse.
fn unevaluated_spans(test: &TestSummary, masked: &str) -> Option<Vec<std::ops::Range<usize>>> {
    let parse = crate::analysis::syntax::parse_clean_source_file_memoized(test.body.as_str())?;
    let span =
        |range: ra_ap_syntax::TextRange| usize::from(range.start())..usize::from(range.end());
    let mut spans = Vec::new();
    for node in parse.tree().syntax().descendants() {
        if let Some(binary) = ast::BinExpr::cast(node.clone()) {
            let guaranteed = match binary.op_kind() {
                Some(ast::BinaryOp::LogicOp(op)) => match binary.lhs() {
                    Some(ast::Expr::Literal(literal)) => matches!(
                        (op, literal.kind()),
                        (ast::LogicOp::And, ast::LiteralKind::Bool(true))
                            | (ast::LogicOp::Or, ast::LiteralKind::Bool(false))
                    ),
                    _ => false,
                },
                _ => continue,
            };
            if !guaranteed && let Some(rhs) = binary.rhs() {
                spans.push(span(rhs.syntax().text_range()));
            }
            continue;
        }
        if let Some(block) =
            ast::LetElse::cast(node.clone()).and_then(|let_else| let_else.block_expr())
        {
            spans.push(span(block.syntax().text_range()));
            continue;
        }
        let Some(call) = ast::MacroCall::cast(node) else {
            continue;
        };
        let Some(input) = call.token_tree() else {
            continue;
        };
        let name = call
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .map(|name| name.text().to_string())
            .unwrap_or_default();
        let range = span(input.syntax().text_range());
        let text = masked.get(range.clone())?;
        if !is_evaluating_macro(&name) || macro_input_may_skip(text) {
            spans.push(range);
        } else if let Some(offset) = lazy_message_offset(&name, text) {
            spans.push(range.start + offset..range.end);
        }
    }
    Some(spans)
}

/// A macro that evaluates each argument expression once, in order.
fn is_evaluating_macro(name: &str) -> bool {
    matches!(
        name,
        "vec"
            | "assert"
            | "assert_eq"
            | "assert_ne"
            | "debug_assert"
            | "debug_assert_eq"
            | "debug_assert_ne"
            | "format"
            | "format_args"
            | "print"
            | "println"
            | "eprint"
            | "eprintln"
            | "write"
            | "writeln"
            | "dbg"
    )
}

/// Where an assertion macro's lazily formatted message starts in its masked
/// input `text` (delimiters included): the byte offset just past the
/// top-level comma that ends its evaluated operands, one for `assert!` /
/// `debug_assert!` and two for the `*_eq!` / `*_ne!` forms. Only that tail is
/// formatted when the assertion fails, so a call there may never run
/// (`assert!(true, "{}", f(5))`); the operands before it always run. `None`
/// when the macro is not an assertion or carries no argument past its
/// operands (a trailing comma alone is not a message).
fn lazy_message_offset(name: &str, text: &str) -> Option<usize> {
    let operands = match name {
        "assert" | "debug_assert" => 1,
        "assert_eq" | "assert_ne" | "debug_assert_eq" | "debug_assert_ne" => 2,
        _ => return None,
    };
    let inner_end = text.len().saturating_sub(1);
    let mut depth = 0i32;
    let mut commas = 0usize;
    for (at, byte) in text.bytes().enumerate().take(inner_end).skip(1) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                commas += 1;
                if commas == operands {
                    let rest = text.get(at + 1..inner_end)?;
                    return (!rest.trim().is_empty()).then_some(at + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether masked macro input text holds a token that may skip or defer a
/// call: `&&`, `|`, `?`, a nested `name!` macro, or a control-flow, closure
/// or `async` keyword.
fn macro_input_may_skip(text: &str) -> bool {
    if text.contains("&&") || text.contains(['|', '?']) {
        return true;
    }
    let bytes = text.as_bytes();
    let mut at = 0usize;
    while at < bytes.len() {
        if !is_ident_byte(bytes[at]) || (at > 0 && is_ident_byte(bytes[at - 1])) {
            at += 1;
            continue;
        }
        let mut end = at;
        while bytes.get(end).copied().is_some_and(is_ident_byte) {
            end += 1;
        }
        let word = &text[at..end];
        let next = text[end..].trim_start();
        if matches!(
            word,
            "if" | "match"
                | "loop"
                | "while"
                | "for"
                | "async"
                | "return"
                | "break"
                | "continue"
                | "move"
                | "fn"
                | "let"
        ) || (next.starts_with('!') && !next.starts_with("!="))
        {
            return true;
        }
        at = end;
    }
    false
}

/// Whether the test body itself declares a same-name `fn` item: by definition
/// another item, wherever its block sits. Read through the shared parser this
/// crate already trusts for item scope (#10162).
fn body_declares_same_name_fn(test: &TestSummary, owner_name: &str) -> bool {
    use ra_ap_syntax::{ast, ast::HasName};
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file_memoized(test.body.as_str())
    else {
        return false;
    };
    parse.tree().syntax().descendants().any(|node| {
        ast::Fn::cast(node)
            .and_then(|function| function.name())
            .is_some_and(|declared| declared.text() == owner_name)
    })
}

/// Whether the test body holds a `use` item naming `owner_name`
/// (`use crate::rival::f;` in a nested block) or a glob import: the bare
/// call may then name the imported function, not the owner.
fn body_imports_same_name(test: &TestSummary, owner_name: &str) -> bool {
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file_memoized(test.body.as_str())
    else {
        // An unparsed body cannot show that no import rebinds the name.
        return true;
    };
    let names_owner = |name: Option<ast::Name>| name.is_some_and(|name| name.text() == owner_name);
    parse.tree().syntax().descendants().any(|node| {
        if let Some(item) = ast::Use::cast(node.clone()) {
            let text = item.syntax().text().to_string();
            // A glob (`use crate::rival::*;`) may bring in the name too.
            return text.contains('*') || count_name_tokens(&text, owner_name) > 0;
        }
        // Any other local binding of the name (`const f: fn(u32) -> u32 =
        // ..`, a `static`, a closure parameter or a pattern) makes a later
        // `f(..)` call something the fold does not evaluate.
        if let Some(item) = ast::Const::cast(node.clone()) {
            return names_owner(item.name());
        }
        if let Some(item) = ast::Static::cast(node.clone()) {
            return names_owner(item.name());
        }
        ast::IdentPat::cast(node).is_some_and(|pat| names_owner(pat.name()))
    })
}

/// Which equality macro family the assertion uses and its first operands.
/// `Some((true, ..))` is the `assert_ne!` family (the asserted relation is
/// inequality); `None` is not an equality assertion at all.
fn equality_assertion_shape(oracle_text: &str) -> Option<(bool, Vec<String>)> {
    EQUALITY_SHAPE_MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        if let Some(shape) = memo.get(oracle_text) {
            return shape.clone();
        }
        let shape = equality_assertion_shape_uncached(oracle_text);
        if memo.len() >= EQUALITY_SHAPE_MEMO_ENTRIES {
            memo.clear();
        }
        memo.insert(oracle_text.to_string(), shape.clone());
        shape
    })
}

/// Per-thread memo of [`equality_assertion_shape`], keyed by the full oracle
/// text (equality, never a hash), so a hit is exactly the shape a fresh call
/// returns. The shape reads only the assertion text, but the verdict asks it
/// once per (seam, related test, oracle) and again per rstest row; masking and
/// splitting the same assertion each time was a quarter of cold repo-exposure
/// evidence on regex (#10932).
const EQUALITY_SHAPE_MEMO_ENTRIES: usize = 4096;

type EqualityShape = Option<(bool, Vec<String>)>;

thread_local! {
    static EQUALITY_SHAPE_MEMO: std::cell::RefCell<std::collections::HashMap<String, EqualityShape>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

fn equality_assertion_shape_uncached(oracle_text: &str) -> Option<(bool, Vec<String>)> {
    let trimmed = oracle_text.trim_start();
    let starts_with_any = |names: &[&str]| {
        names.iter().any(|name| {
            trimmed.starts_with(name) || trimmed.starts_with(format!("::{name}").as_str())
        })
    };
    let asserts_inequality = starts_with_any(&["assert_ne!", "debug_assert_ne!"]);
    let asserts_equality = starts_with_any(&["assert_eq!", "debug_assert_eq!"]);
    if !asserts_equality && !asserts_inequality {
        return None;
    }
    let arguments = equality_assertion_arguments(oracle_text)?;
    Some((asserts_inequality, arguments))
}

/// The call arguments when `operand` is a bare-name call to `owner_name`
/// (`owner(..)`). See the in-function guard for why receivers and
/// qualified paths stay not evaluable.
fn owner_call_arguments(operand: &str, owner_name: &str) -> Option<Vec<String>> {
    let trimmed = operand.trim();
    let (name_start, open) = super::named_call_span(trimmed, owner_name)?;
    let before = trimmed[..name_start].trim_end();
    // A bare name only: a method receiver names a different entity than the
    // free function the seam owns, and a qualified path cannot be resolved
    // to the owner's module from the assertion alone, so both stay not
    // evaluable rather than folding against a body the assertion never
    // called (#6701 review).
    if !before.is_empty() {
        return None;
    }
    let inside = super::delimited_contents_at(trimmed, open)?;
    // The call must consume the whole operand: `owner(1).abs()` or
    // `owner(1) + 1` asserts a value the fold of `owner(1)` never computed,
    // so a trailing expression leaves the pair not evaluable instead of
    // contradicting against a transformed result.
    let bytes = trimmed.as_bytes();
    let mut depth = 0i32;
    let mut close = None;
    for (offset, byte) in bytes[open..].iter().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    if !trimmed[close + 1..].trim().is_empty() {
        return None;
    }
    Some(super::split_top_level_commas(&inside))
}

/// The owner call's arguments when `operand` is `owner(..).await` or
/// `wrapper(owner(..))` with a single-identifier wrapper and nothing else
/// around the call.
fn wrapped_owner_call_arguments(operand: &str, owner_name: &str) -> Option<Vec<String>> {
    let trimmed = operand.trim();
    // `owner(..).await` is the same call read through the executor.
    if let Some(call) = trimmed.strip_suffix(".await") {
        return owner_call_arguments(call, owner_name);
    }
    let name_end = trimmed.find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))?;
    if name_end == 0 || trimmed[..name_end] == *owner_name {
        return None;
    }
    let rest = trimmed[name_end..].trim_start();
    let inner = rest.strip_prefix('(')?.strip_suffix(')')?;
    owner_call_arguments(inner, owner_name)
}

/// The owner call's arguments when `operand` is a path-qualified call
/// `crate_or_module::owner(..)`, optionally awaited (#15414). Invisibility
/// only: equal values at every asserted input can only withhold credit, so
/// reading a path the assertion alone cannot resolve to the owner's module
/// risks a missed credit, never a false one. [`owner_call_arguments`] keeps
/// refusing the path for its credit-granting callers (#6701 review).
fn qualified_owner_call_arguments(operand: &str, owner_name: &str) -> Option<Vec<String>> {
    let trimmed = operand.trim();
    let call = trimmed.strip_suffix(".await").unwrap_or(trimmed).trim_end();
    let open = super::named_call_open_paren_index(call, owner_name)?;
    let name_start = open - owner_name.len();
    let path = call[..name_start].strip_suffix("::")?;
    let path = path.strip_prefix("::").unwrap_or(path);
    // Plain identifier segments only (`billing::fees::`): a receiver, a
    // generic or a turbofish names something the fold does not model.
    let plain_segment = |segment: &str| {
        !segment.is_empty()
            && !segment.starts_with(|ch: char| ch.is_ascii_digit())
            && segment
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    };
    if !path.split("::").all(plain_segment) {
        return None;
    }
    owner_call_arguments(&call[name_start..], owner_name)
}

/// Evaluate the owner's body as a pure integer function of `arguments`.
/// Free functions only: a method or nested fn is reached through a receiver
/// or closure that the bare-path assertion does not name.
fn fold_owner_call(owner: &FunctionSummary, arguments: &[i128]) -> Option<i128> {
    fold_function_text(owner.body.as_str(), arguments)
}

/// Fold a single-argument owner body at one integer input (#9478 path-value pin).
pub(in crate::analysis) fn fold_owner_body_at(body: &str, argument: i128) -> Option<i128> {
    fold_function_text(body, &[argument])
}

/// [`fold_owner_call`] over the function's source text, so a baseline body
/// can be folded beside the current one.
fn fold_function_text(body: &str, arguments: &[i128]) -> Option<i128> {
    match fold_function_value(body, arguments)? {
        Value::Int(value) => Some(value),
        Value::Bool(_) => None,
    }
}

/// Keep the parser's result type so the narrow boolean caller can inspect it.
/// Existing integer callers still reject a boolean through `fold_function_text`.
///
/// Everything that does not depend on `arguments` (the parse, the parameter
/// list, the range tail or the masked and tokenized block) is read once per
/// body in a run scope: one owner is folded once per related assertion of
/// every changed line it holds, and re-reading the body each time made a
/// long owner cost its length squared (#11738).
fn fold_function_value(body: &str, arguments: &[i128]) -> Option<Value> {
    fold_function_value_within(body, arguments, None)
}

/// [`fold_function_value`], with every arithmetic result the body computes
/// also held to `operand_range` when the return type names no integer width.
/// A peeled boolean payload (`Some(x + 1 > 0)` read as `-> bool`) or a `bool`
/// tuple component has no return width to guard its intermediates, so its
/// caller passes the parameters' shared declared width: a result outside it
/// is one the real owner overflows on, and the fold is `None` instead of an
/// exact-arithmetic answer (#16400). A range-shaped tail, whose bounds are
/// read without a width check, is refused under the guard. Integer literals
/// are not checked against it.
fn fold_function_value_within(
    body: &str,
    arguments: &[i128],
    operand_range: Option<(i128, i128)>,
) -> Option<Value> {
    let plan = run_memo::memoize(Product::OwnerFoldPlan, 0, body, || {
        Rc::new(FoldPlan::read(body))
    });
    plan.as_ref().as_ref()?.fold(arguments, operand_range)
}

/// The argument-independent reading of one function text for the fold.
struct FoldPlan {
    names: Vec<String>,
    widths: Vec<Option<(i128, i128)>>,
    fold_range: Option<(i128, i128)>,
    block: FoldPlanBlock,
    /// Whether the token block holds a decimal integer literal with a type
    /// suffix (`255u8`). The tokenizer drops the suffix, so under the
    /// operand-width guard such a literal could compute in a narrower type
    /// than the guard checks, and a guarded fold refuses (#16400).
    suffixed_literal: bool,
}

/// What the owner's block folds through: its range-shaped tail when it is
/// one, else its tokens.
enum FoldPlanBlock {
    Tail(RangeTail),
    Tokens(Vec<Token>),
}

impl FoldPlan {
    fn read(body: &str) -> Option<Self> {
        #[cfg(test)]
        FOLD_PLAN_READS.with(|reads| reads.set(reads.get() + 1));
        let parse = parse_clean_source_file(body)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        for ancestor in function.syntax().ancestors().skip(1) {
            if ast::Impl::can_cast(ancestor.kind())
                || ast::Trait::can_cast(ancestor.kind())
                || ast::Fn::can_cast(ancestor.kind())
            {
                return None;
            }
        }
        let param_list = function.param_list()?;
        if param_list.self_param().is_some() {
            return None;
        }
        let mut names = Vec::new();
        let mut widths = Vec::new();
        for param in param_list.params() {
            let ast::Pat::IdentPat(ident) = param.pat()? else {
                return None;
            };
            // A subpattern (`x @ (a, b)`) does not bind the written name alone.
            if ident.pat().is_some() {
                return None;
            }
            names.push(ident.name()?.text().to_string());
            // A declared-width parameter bounds the inputs the real function
            // accepts; an argument outside it names a call that cannot compile.
            let width = param
                .ty()
                .and_then(|ty| declared_integer_range(&ty.syntax().text().to_string()));
            widths.push(width);
        }
        // The fold uses the return type's declared width when it is a
        // recognized integer type: release builds wrap at that width, so a
        // mathematical result outside it does not describe a value the owner
        // can return and the pair stays not evaluable instead of contradicting
        // a passing wrapping assertion (#6701 review).
        // No recognized return type: the fold keeps exact i128 arithmetic,
        // which can only withhold credit.
        let fold_range = function
            .ret_type()
            .and_then(|ret| declared_integer_range(&ret.syntax().text().to_string()));
        let block = function.body()?;
        let mut suffixed_literal = false;
        let block = match RangeTail::of_block(&block) {
            Some(tail) => FoldPlanBlock::Tail(tail),
            None => {
                // Comments and strings carry no arithmetic; masking them first
                // keeps the tokenizer away from brace-bearing content inside
                // either.
                let masked = crate::analysis::extract::mask_comments_and_strings(
                    &block.syntax().text().to_string(),
                );
                suffixed_literal = has_suffixed_decimal_literal(&masked);
                FoldPlanBlock::Tokens(tokenize(&masked)?)
            }
        };
        Some(Self {
            names,
            widths,
            fold_range,
            block,
            suffixed_literal,
        })
    }

    fn fold(&self, arguments: &[i128], operand_range: Option<(i128, i128)>) -> Option<Value> {
        if self.names.len() != arguments.len() {
            return None;
        }
        for (width, value) in self.widths.iter().zip(arguments.iter().copied()) {
            if let Some((low, high)) = width
                && !(*low..=*high).contains(&value)
            {
                return None;
            }
        }
        let environment: BTreeMap<String, i128> = self
            .names
            .iter()
            .cloned()
            .zip(arguments.iter().copied())
            .collect();
        // The operand guard stands in only where no return width does. Of the
        // range-shaped tails only membership is read under it: its endpoints
        // are one literal or one parameter each, and a membership test cannot
        // overflow. A reduction or match tail computes a value the guard does
        // not check, so a guarded fold refuses it. A suffixed literal may
        // compute in a narrower type than the guard, so it refuses too.
        // Arithmetic with no type link to a parameter
        // (`(if x == 2 { 2147483647 } else { 0 }) + 1`) computes in `i32`,
        // the unsuffixed-literal default, so a guarded result must fit `i32`
        // as well as the parameters' width (#16447 review): every
        // intermediate then fits whichever of the two types it has.
        let guarded = self.fold_range.is_none() && operand_range.is_some();
        // Every recognized integer range holds zero, so the intersection is
        // never empty.
        let range = self.fold_range.or(operand_range.map(|(low, high)| {
            (
                low.max(i128::from(i32::MIN)),
                high.min(i128::from(i32::MAX)),
            )
        }));
        match &self.block {
            FoldPlanBlock::Tail(tail) if guarded && !tail.is_membership() => None,
            FoldPlanBlock::Tokens(_) if guarded && self.suffixed_literal => None,
            FoldPlanBlock::Tail(tail) => tail.fold(&environment, self.fold_range),
            FoldPlanBlock::Tokens(tokens) => {
                let uniform = self
                    .fold_range
                    .filter(|range| self.widths.iter().all(|width| *width == Some(*range)));
                fold_block(tokens, &environment, range, uniform)
            }
        }
    }
}

mod branch_index;
mod branch_line;
mod owner_fold;
mod tuple_guard;
pub(in crate::analysis) use branch_line::changed_line_reached;
use owner_fold::{Folded, OwnerFold, literal_receiver_call};
pub(in crate::analysis) use tuple_guard::tuple_branch_reached;

#[cfg(test)]
mod fold_plan;

#[cfg(test)]
thread_local! {
    /// How many function texts this thread has read for the fold.
    pub(in crate::analysis::test_grip_evidence) static FOLD_PLAN_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// #14419: an owner whose whole body is one range-shaped tail the token fold
/// cannot read: an integer range consumed by a closed reduction
/// (`(lo..hi).sum()`, `.count()`, `.product()`), a membership test
/// (`(lo..=hi).contains(&x)`), either optionally cast `as` a recognized
/// integer type, or a `match` on one parameter whose arms are integer
/// literals, literal range patterns, `|` alternatives of those, or `_`.
/// Endpoints and arm values must each be one integer literal or one owner
/// parameter ([`plain_operand`]: no typed intermediate arithmetic); the block holds no statement; reductions take no arguments or
/// turbofish; match arms carry no guard. Any other shape is `None` and the
/// token fold decides as before.
enum RangeTail {
    Reduction {
        range: TailRange,
        reduction: Reduction,
        cast: Option<(i128, i128)>,
    },
    Contains {
        range: TailRange,
        subject: String,
    },
    Match {
        subject: String,
        arms: Vec<(Vec<ArmPattern>, String)>,
    },
}

/// A range's endpoint texts (`None` for an open side) and inclusivity.
struct TailRange {
    start: Option<String>,
    end: Option<String>,
    inclusive: bool,
}

enum ArmPattern {
    Wildcard,
    Literal(String),
    Range(TailRange),
}

#[derive(Clone, Copy)]
enum Reduction {
    Sum,
    Count,
    Product,
}

/// The expression text when it carries no comment or string the fold would
/// have to read past.
fn plain_text(node: &impl AstNode) -> Option<String> {
    let text = node.syntax().text().to_string();
    (crate::analysis::extract::mask_comments_and_strings(&text) == text).then_some(text)
}

/// [`plain_text`] restricted to one integer literal (optionally negated) or
/// one bare name. The range-tail fold has no typed intermediate arithmetic:
/// `(n + 1) / 2` at `n: u8 = 255` wraps to 0 in unchecked Rust while an
/// untyped fold reads 128, so an operand that computes anything is not read.
fn plain_operand(node: &impl AstNode) -> Option<String> {
    let text = plain_text(node)?;
    let trimmed = text.trim();
    let digits = trimmed.strip_prefix('-').unwrap_or(trimmed).trim_start();
    let literal = digits.starts_with(|ch: char| ch.is_ascii_digit())
        && digits
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    let name = trimmed.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        && trimmed
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    (literal || name).then_some(text)
}

/// An optional range endpoint's text: an open side is `Some(None)`, an
/// endpoint the fold cannot read is `None`.
fn endpoint_text(endpoint: Option<impl AstNode>) -> Option<Option<String>> {
    match endpoint {
        Some(endpoint) => plain_operand(&endpoint).map(Some),
        None => Some(None),
    }
}

fn strip_parens(mut expr: ast::Expr) -> Option<ast::Expr> {
    while let ast::Expr::ParenExpr(paren) = expr {
        expr = paren.expr()?;
    }
    Some(expr)
}

fn plain_name(expr: &ast::Expr) -> Option<String> {
    let ast::Expr::PathExpr(path) = expr else {
        return None;
    };
    let path = path.path()?;
    if path.qualifier().is_some() {
        return None;
    }
    let segment = path.segment()?;
    if segment.generic_arg_list().is_some() {
        return None;
    }
    Some(segment.name_ref()?.text().to_string())
}

impl TailRange {
    fn of_expr(range: &ast::RangeExpr) -> Option<Self> {
        Some(Self {
            start: endpoint_text(range.start())?,
            end: endpoint_text(range.end())?,
            inclusive: matches!(range.op_kind()?, ast::RangeOp::Inclusive),
        })
    }

    fn of_pat(range: &ast::RangePat) -> Option<Self> {
        Some(Self {
            start: endpoint_text(range.start())?,
            end: endpoint_text(range.end())?,
            inclusive: matches!(range.op_kind()?, ast::RangeOp::Inclusive),
        })
    }

    /// The half-open integer interval `[start, stop)` the range covers, with
    /// open sides as `None`.
    fn bounds(&self, environment: &BTreeMap<String, i128>) -> Option<(Option<i128>, Option<i128>)> {
        let start = match &self.start {
            Some(text) => Some(fold_expression(text, environment)?),
            None => None,
        };
        let stop = match &self.end {
            Some(text) => {
                let end = fold_expression(text, environment)?;
                Some(if self.inclusive {
                    end.checked_add(1)?
                } else {
                    end
                })
            }
            None if self.inclusive => return None,
            None => None,
        };
        Some((start, stop))
    }

    fn contains(&self, value: i128, environment: &BTreeMap<String, i128>) -> Option<bool> {
        let (start, stop) = self.bounds(environment)?;
        Some(start.is_none_or(|start| start <= value) && stop.is_none_or(|stop| value < stop))
    }
}

impl RangeTail {
    /// Whether this tail is a membership test (`(lo..hi).contains(&x)`).
    fn is_membership(&self) -> bool {
        matches!(self, Self::Contains { .. })
    }

    fn of_block(block: &ast::BlockExpr) -> Option<Self> {
        let list = block.stmt_list()?;
        if list.statements().next().is_some() {
            return None;
        }
        let mut tail = strip_parens(list.tail_expr()?)?;
        let mut cast = None;
        if let ast::Expr::CastExpr(cast_expr) = &tail {
            let ty = cast_expr.ty()?.syntax().text().to_string();
            cast = Some(declared_integer_range(&ty)?);
            tail = strip_parens(cast_expr.expr()?)?;
        }
        match tail {
            ast::Expr::MethodCallExpr(call) => Self::of_method_call(&call, cast),
            ast::Expr::MatchExpr(matched) if cast.is_none() => Self::of_match(&matched),
            _ => None,
        }
    }

    fn of_method_call(call: &ast::MethodCallExpr, cast: Option<(i128, i128)>) -> Option<Self> {
        if call.generic_arg_list().is_some() {
            return None;
        }
        let ast::Expr::RangeExpr(range_expr) = strip_parens(call.receiver()?)? else {
            return None;
        };
        let range = TailRange::of_expr(&range_expr)?;
        let name = call.name_ref()?.text().to_string();
        let mut arguments = call.arg_list()?.args();
        let reduction = match name.as_str() {
            "contains" if cast.is_none() => {
                let argument = strip_parens(arguments.next()?)?;
                if arguments.next().is_some() {
                    return None;
                }
                let ast::Expr::RefExpr(reference) = argument else {
                    return None;
                };
                if reference.mut_token().is_some() {
                    return None;
                }
                let subject = plain_name(&strip_parens(reference.expr()?)?)?;
                return Some(Self::Contains { range, subject });
            }
            "sum" => Reduction::Sum,
            "count" => Reduction::Count,
            "product" => Reduction::Product,
            _ => return None,
        };
        if arguments.next().is_some() || range.start.is_none() || range.end.is_none() {
            return None;
        }
        Some(Self::Reduction {
            range,
            reduction,
            cast,
        })
    }

    fn of_match(matched: &ast::MatchExpr) -> Option<Self> {
        let subject = plain_name(&strip_parens(matched.expr()?)?)?;
        let mut arms = Vec::new();
        for arm in matched.match_arm_list()?.arms() {
            // A `#[cfg]` arm may be compiled out before matching.
            if arm.guard().is_some() || arm.attrs().next().is_some() {
                return None;
            }
            let patterns = match arm.pat()? {
                ast::Pat::OrPat(alternatives) => alternatives
                    .pats()
                    .map(|pat| ArmPattern::of(&pat))
                    .collect::<Option<Vec<_>>>()?,
                pat => vec![ArmPattern::of(&pat)?],
            };
            arms.push((patterns, plain_operand(&arm.expr()?)?));
        }
        Some(Self::Match { subject, arms })
    }

    /// The tail's value at `environment`. A negative reduction start, a
    /// range too long to multiply out, a value outside the cast or declared
    /// return width (the real owner would overflow or wrap), or a match no
    /// arm covers is `None`.
    fn fold(
        &self,
        environment: &BTreeMap<String, i128>,
        fold_range: Option<(i128, i128)>,
    ) -> Option<Value> {
        let within = |value: i128, range: Option<(i128, i128)>| match range {
            Some((low, high)) if !(low..=high).contains(&value) => None,
            _ => Some(value),
        };
        match self {
            Self::Reduction {
                range,
                reduction,
                cast,
            } => {
                let (Some(start), Some(stop)) = range.bounds(environment)? else {
                    return None;
                };
                // A sum or product accumulates in the owner's return type,
                // so its width must be known: an unresolved alias (`Byte`)
                // or a cast (whose source width is the inferred element
                // type) could wrap where the fold sees an unequal value.
                // `count()` accumulates in `usize`.
                if !matches!(reduction, Reduction::Count)
                    && (cast.is_some() || fold_range.is_none())
                {
                    return None;
                }
                let value = reduce(*reduction, start, stop)?;
                let value = within(value, *cast)?;
                within(value, fold_range).map(Value::Int)
            }
            Self::Contains { range, subject } => {
                let value = *environment.get(subject)?;
                range.contains(value, environment).map(Value::Bool)
            }
            Self::Match { subject, arms } => {
                let value = *environment.get(subject)?;
                for (patterns, result) in arms {
                    let mut hit = false;
                    for pattern in patterns {
                        hit |= match pattern {
                            ArmPattern::Wildcard => true,
                            ArmPattern::Literal(text) => {
                                fold_expression(text, environment)? == value
                            }
                            ArmPattern::Range(range) => range.contains(value, environment)?,
                        };
                    }
                    if hit {
                        let value = fold_expression(result, environment)?;
                        return within(value, fold_range).map(Value::Int);
                    }
                }
                None
            }
        }
    }
}

impl ArmPattern {
    fn of(pat: &ast::Pat) -> Option<Self> {
        match pat {
            ast::Pat::WildcardPat(_) => Some(Self::Wildcard),
            ast::Pat::LiteralPat(literal) => Some(Self::Literal(plain_operand(literal)?)),
            ast::Pat::RangePat(range) => Some(Self::Range(TailRange::of_pat(range)?)),
            _ => None,
        }
    }
}

/// One closed reduction over the integers `[start, stop)`. A negative start
/// (partial sums or products could overflow while the total fits) or a
/// product of more than 64 terms is `None`.
fn reduce(reduction: Reduction, start: i128, stop: i128) -> Option<i128> {
    const MAX_PRODUCT_TERMS: i128 = 64;
    if start < 0 {
        return None;
    }
    let length = stop.checked_sub(start)?.max(0);
    match reduction {
        Reduction::Count => Some(length),
        Reduction::Sum if length == 0 => Some(0),
        Reduction::Sum => start
            .checked_add(stop.checked_sub(1)?)?
            .checked_mul(length)?
            .checked_div(2),
        Reduction::Product if length > MAX_PRODUCT_TERMS => None,
        Reduction::Product => {
            let mut product = 1i128;
            for factor in start..stop {
                product = product.checked_mul(factor)?;
            }
            Some(product)
        }
    }
}

/// The inclusive value range a recognized Rust integer type admits, or
/// `None` for anything else: `u128`/`i128` exceed the fold's i128
/// arithmetic, and pointer-sized types depend on the analysis target's
/// width, which no established input names here — a fold at the wrong
/// width could contradict a passing wrapping assertion, so they stay not
/// evaluable (#6701 review).
fn declared_integer_range(ty: &str) -> Option<(i128, i128)> {
    // The parser's return-type node carries its `->` arrow; parameter types
    // are bare.
    let compact = ty.replace(' ', "").trim_start_matches("->").to_string();
    match compact.as_str() {
        "u8" => Some((0, i128::from(u8::MAX))),
        "u16" => Some((0, i128::from(u16::MAX))),
        "u32" => Some((0, i128::from(u32::MAX))),
        "u64" => Some((0, i128::from(u64::MAX))),
        "i8" => Some((i128::from(i8::MIN), i128::from(i8::MAX))),
        "i16" => Some((i128::from(i16::MIN), i128::from(i16::MAX))),
        "i32" => Some((i128::from(i32::MIN), i128::from(i32::MAX))),
        "i64" => Some((i128::from(i64::MIN), i128::from(i64::MAX))),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Int(i128),
    Ident(String),
    Symbol(&'static str),
}

const INTEGER_SUFFIXES: [&str; 12] = [
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
];

/// Whether `text` holds a decimal integer literal followed by a type
/// suffix (`255u8`, `1_000i64`). Digits inside a name (`x1`) and radix
/// literals, whose suffix the tokenizer already refuses, do not count.
fn has_suffixed_decimal_literal(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_alphabetic() || byte == b'_' {
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
            {
                index += 1;
            }
            continue;
        }
        if byte.is_ascii_digit() {
            if byte == b'0' && matches!(bytes.get(index + 1), Some(b'x' | b'b' | b'o')) {
                index += 2;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
                continue;
            }
            while index < bytes.len() && (bytes[index].is_ascii_digit() || bytes[index] == b'_') {
                index += 1;
            }
            if index < bytes.len() && bytes[index].is_ascii_alphabetic() {
                return true;
            }
            continue;
        }
        index += 1;
    }
    false
}

/// Tokenize masked Rust expression text. Any byte the fold grammar cannot
/// mean (`?`, `|`, `.`, `:`), a non-suffix identifier glued to a number, or
/// a non-ASCII byte fails the whole fold.
fn tokenize(text: &str) -> Option<Vec<Token>> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        // `0xF0`, `0b1010`: radix literals, for the masks and shifts the fold
        // evaluates. A type suffix after one is left to fail the fold.
        if byte == b'0'
            && let Some(radix) = match bytes.get(index + 1) {
                Some(b'x') => Some(16),
                Some(b'b') => Some(2),
                _ => None,
            }
        {
            let start = index + 2;
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            let digits = text[start..end].replace('_', "");
            let value = i128::from_str_radix(&digits, radix).ok()?;
            tokens.push(Token::Int(value));
            index = end;
            continue;
        }
        if byte.is_ascii_digit() {
            let start = index;
            while index < bytes.len() && (bytes[index].is_ascii_digit() || bytes[index] == b'_') {
                index += 1;
            }
            let digits_end = index;
            if index < bytes.len() && (bytes[index].is_ascii_alphabetic() || bytes[index] == b'_') {
                let suffix_start = index;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
                if !INTEGER_SUFFIXES.contains(&&text[suffix_start..index]) {
                    return None;
                }
            }
            let digits = text[start..digits_end].replace('_', "");
            let value = digits.parse::<i128>().ok()?;
            tokens.push(Token::Int(value));
            continue;
        }
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = index;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
            {
                index += 1;
            }
            tokens.push(Token::Ident(text[start..index].to_string()));
            continue;
        }
        let two_byte_symbol = |pair: &[u8]| match pair {
            [b'=', b'='] => "==",
            [b'!', b'='] => "!=",
            [b'<', b'='] => "<=",
            [b'>', b'='] => ">=",
            [b'&', b'&'] => "&&",
            [b'|', b'|'] => "||",
            [b'<', b'<'] => "<<",
            [b'>', b'>'] => ">>",
            _ => "",
        };
        let symbol = if index + 2 <= bytes.len() {
            two_byte_symbol(&bytes[index..index + 2])
        } else {
            ""
        };
        let symbol = if !symbol.is_empty() {
            symbol
        } else if !byte.is_ascii() {
            return None;
        } else {
            match byte {
                b'<' => "<",
                b'>' => ">",
                b'+' => "+",
                b'-' => "-",
                b'*' => "*",
                b'/' => "/",
                b'%' => "%",
                b'&' => "&",
                b'|' => "|",
                b'^' => "^",
                b'!' => "!",
                b'(' => "(",
                b')' => ")",
                b'{' => "{",
                b'}' => "}",
                b',' => ",",
                b';' => ";",
                // A method call's dot (`x.min(5)`): it follows a value and
                // precedes a name. A float's dot (`0.85`) is followed by a
                // digit and still fails the whole fold.
                b'.' if matches!(
                    tokens.last(),
                    Some(Token::Int(_) | Token::Ident(_) | Token::Symbol(")"))
                ) && bytes
                    .get(index + 1)
                    .is_some_and(|next| next.is_ascii_alphabetic()) =>
                {
                    "."
                }
                _ => return None,
            }
        };
        index += symbol.len();
        tokens.push(Token::Symbol(symbol));
    }
    Some(tokens)
}

/// A folded value: the only two types a pure integer fold produces.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Value {
    Int(i128),
    Bool(bool),
}

struct Parser<'a> {
    tokens: &'a [Token],
    position: usize,
    environment: &'a BTreeMap<String, i128>,
    /// #13037: `bool` bindings, read only by the strict return-seam reach
    /// fold. Every other fold binds integers alone and leaves this empty.
    bools: Option<&'a BTreeMap<String, bool>>,
    /// The owner return type's declared width when recognized, else the
    /// parameters' shared operand width a `bool`-valued fold is held to
    /// (#16400). Every arithmetic result inside the body must fit it: release
    /// builds wrap at the declared width and debug builds panic, so a
    /// mathematical value outside the range does not describe a value the
    /// owner can return.
    range: Option<(i128, i128)>,
    /// The shared declared range when every parameter and the return type
    /// are the same recognized integer type. The shifts and the saturating
    /// methods depend on the operand's own width, which the return range
    /// stands for only then: a comparison or a differently typed parameter
    /// can hold a value of another width.
    uniform: Option<(i128, i128)>,
}

impl<'a> Parser<'a> {
    /// The bit width of the uniform integer type, when there is one.
    fn uniform_bits(&self) -> Option<u32> {
        let (low, high) = self.uniform?;
        let magnitude = 128 - u128::try_from(high).ok()?.leading_zeros();
        Some(if low < 0 { magnitude + 1 } else { magnitude })
    }

    fn check_range(&self, value: i128) -> Option<i128> {
        match self.range {
            Some((low, high)) if !(low..=high).contains(&value) => None,
            _ => Some(value),
        }
    }
}

impl<'a> Parser<'a> {
    fn peek_symbol(&self) -> Option<&'static str> {
        match self.tokens.get(self.position) {
            Some(Token::Symbol(symbol)) => Some(symbol),
            _ => None,
        }
    }

    fn peek_ident(&self) -> Option<&str> {
        match self.tokens.get(self.position) {
            Some(Token::Ident(name)) => Some(name.as_str()),
            _ => None,
        }
    }

    fn eat_symbol(&mut self, symbol: &str) -> bool {
        if self.peek_symbol() == Some(symbol) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn expect_symbol(&mut self, symbol: &str) -> Option<()> {
        self.eat_symbol(symbol).then_some(())
    }

    /// A `{ .. }` block: a sequence of expression statements and one optional
    /// trailing expression. `let` bindings, `return`, and any statement shape
    /// outside the fold leave it unevaluated instead of being guessed at.
    fn parse_block_value(&mut self) -> Option<Value> {
        self.expect_symbol("{")?;
        let mut value = None;
        loop {
            match self.tokens.get(self.position) {
                None => return None,
                Some(Token::Symbol("}")) => {
                    self.position += 1;
                    return value;
                }
                _ => {}
            }
            if matches!(self.peek_ident(), Some("let" | "return")) {
                return None;
            }
            value = Some(self.parse_expression()?);
            match self.peek_symbol() {
                Some(";") => {
                    self.position += 1;
                    value = None;
                }
                Some("}") => {}
                _ => return None,
            }
        }
    }

    fn parse_expression(&mut self) -> Option<Value> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Option<Value> {
        let mut left = self.parse_and()?;
        while self.eat_symbol("||") {
            // Rust short-circuits: a deciding LHS never evaluates the RHS,
            // so an undefined RHS (a division by zero the run never reaches)
            // must not make the fold silent (#6701 review).
            if bool_value(left)? {
                self.skip_expression()?;
                left = Value::Bool(true);
            } else {
                left = Value::Bool(bool_value(self.parse_and()?)?);
            }
        }
        Some(left)
    }

    fn parse_and(&mut self) -> Option<Value> {
        let mut left = self.parse_comparison()?;
        while self.eat_symbol("&&") {
            if !bool_value(left)? {
                // Only the `&&` right operand is short-circuited. Skipping at
                // the `||` level would also eat a following `||` chain, so
                // `a < 0 && b > 100 || c >= t` folded `false` where it is
                // `true` (#14496 review).
                self.skip_and()?;
                left = Value::Bool(false);
            } else {
                left = Value::Bool(bool_value(self.parse_comparison()?)?);
            }
        }
        Some(left)
    }

    /// Consumes one expression's tokens without evaluating it (the untaken
    /// branch of an `if` or the short-circuited side of `&&`/`||`): balanced
    /// delimiters, no semantics. `let`/`return`/calls stay un-parseable so
    /// a skipped region cannot smuggle new grammar in.
    fn skip_expression(&mut self) -> Option<()> {
        self.skip_or()
    }

    fn skip_or(&mut self) -> Option<()> {
        self.skip_and()?;
        while self.eat_symbol("||") {
            self.skip_and()?;
        }
        Some(())
    }

    fn skip_and(&mut self) -> Option<()> {
        self.skip_comparison()?;
        while self.eat_symbol("&&") {
            self.skip_comparison()?;
        }
        Some(())
    }

    fn skip_comparison(&mut self) -> Option<()> {
        self.skip_bitwise()?;
        if matches!(
            self.peek_symbol(),
            Some("==" | "!=" | "<" | "<=" | ">" | ">=")
        ) {
            self.position += 1;
            self.skip_bitwise()?;
        }
        Some(())
    }

    fn skip_bitwise(&mut self) -> Option<()> {
        self.skip_additive()?;
        while matches!(self.peek_symbol(), Some("|" | "^" | "&" | "<<" | ">>")) {
            self.position += 1;
            self.skip_additive()?;
        }
        Some(())
    }

    fn skip_additive(&mut self) -> Option<()> {
        self.skip_multiplicative()?;
        while matches!(self.peek_symbol(), Some("+" | "-")) {
            self.position += 1;
            self.skip_multiplicative()?;
        }
        Some(())
    }

    fn skip_multiplicative(&mut self) -> Option<()> {
        self.skip_unary()?;
        while matches!(self.peek_symbol(), Some("*" | "/" | "%")) {
            self.position += 1;
            self.skip_unary()?;
        }
        Some(())
    }

    fn skip_unary(&mut self) -> Option<()> {
        if matches!(self.peek_symbol(), Some("-" | "!")) {
            self.position += 1;
            return self.skip_unary();
        }
        self.skip_primary()
    }

    fn skip_primary(&mut self) -> Option<()> {
        match self.tokens.get(self.position) {
            Some(Token::Symbol("(")) => {
                self.position += 1;
                self.skip_or()?;
                self.expect_symbol(")")
            }
            Some(Token::Symbol("{")) => self.skip_balanced_braces(),
            Some(Token::Ident(name)) if name == "if" => {
                self.position += 1;
                self.skip_or()?;
                self.skip_balanced_braces()?;
                if self.peek_ident() == Some("else") {
                    self.position += 1;
                    if self.peek_ident() == Some("if") {
                        self.position += 1;
                        self.skip_or()?;
                        self.skip_balanced_braces()?;
                    } else {
                        self.skip_balanced_braces()?;
                    }
                }
                Some(())
            }
            Some(Token::Int(_) | Token::Ident(_)) => {
                self.position += 1;
                Some(())
            }
            _ => None,
        }
    }

    /// Consumes one balanced `{ .. }` region without evaluating it.
    fn skip_balanced_braces(&mut self) -> Option<()> {
        self.expect_symbol("{")?;
        let mut depth = 1i32;
        while depth > 0 {
            match self.tokens.get(self.position) {
                Some(Token::Symbol("{")) => depth += 1,
                Some(Token::Symbol("}")) => depth -= 1,
                None => return None,
                _ => {}
            }
            self.position += 1;
        }
        Some(())
    }

    fn parse_comparison(&mut self) -> Option<Value> {
        let left = self.parse_bit_or()?;
        let Some(op) = self.peek_symbol() else {
            return Some(left);
        };
        if !matches!(op, "==" | "!=" | "<" | "<=" | ">" | ">=") {
            return Some(left);
        }
        self.position += 1;
        let right = self.parse_bit_or()?;
        match (left, right) {
            (Value::Int(left), Value::Int(right)) => {
                let result = match op {
                    "==" => left == right,
                    "!=" => left != right,
                    "<" => left < right,
                    "<=" => left <= right,
                    ">" => left > right,
                    _ => left >= right,
                };
                Some(Value::Bool(result))
            }
            (Value::Bool(left), Value::Bool(right)) if matches!(op, "==" | "!=") => {
                Some(Value::Bool(if op == "==" {
                    left == right
                } else {
                    left != right
                }))
            }
            _ => None,
        }
    }

    /// One left-associative integer level of the bitwise operators, between
    /// comparison and addition in Rust's precedence: `|` below `^` below `&`
    /// below the shifts. `next` parses the tighter level.
    fn parse_bit_level(
        &mut self,
        symbols: &[&'static str],
        next: fn(&mut Self) -> Option<Value>,
    ) -> Option<Value> {
        let mut left = next(self)?;
        loop {
            let Some(op) = self.peek_symbol().filter(|symbol| symbols.contains(symbol)) else {
                return Some(left);
            };
            self.position += 1;
            let right = next(self)?;
            let (Value::Int(left_value), Value::Int(right_value)) = (left, right) else {
                return None;
            };
            let value = match op {
                "|" => left_value | right_value,
                "^" => left_value ^ right_value,
                "&" => left_value & right_value,
                // A shift past the integer's width panics in a debug build
                // and loses bits in a release build; an amount at or past the
                // width, or a left shift whose result overflows the declared
                // width, is not a value the owner returns. The width is known
                // only for a uniform integer type.
                "<<" | ">>" => {
                    let bits = self.uniform_bits()?;
                    let amount = u32::try_from(right_value)
                        .ok()
                        .filter(|amount| *amount < bits)?;
                    if op == "<<" {
                        left_value.checked_mul(1i128.checked_shl(amount)?)?
                    } else {
                        left_value >> amount
                    }
                }
                _ => return None,
            };
            left = Value::Int(self.check_range(value)?);
        }
    }

    fn parse_bit_or(&mut self) -> Option<Value> {
        self.parse_bit_level(&["|"], Self::parse_bit_xor)
    }

    fn parse_bit_xor(&mut self) -> Option<Value> {
        self.parse_bit_level(&["^"], Self::parse_bit_and)
    }

    fn parse_bit_and(&mut self) -> Option<Value> {
        self.parse_bit_level(&["&"], Self::parse_shift)
    }

    fn parse_shift(&mut self) -> Option<Value> {
        self.parse_bit_level(&["<<", ">>"], Self::parse_additive)
    }

    fn parse_additive(&mut self) -> Option<Value> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let op = match self.peek_symbol() {
                Some("+") => "+",
                Some("-") => "-",
                _ => return Some(left),
            };
            self.position += 1;
            let right = self.parse_multiplicative()?;
            let Value::Int(left_value) = left else {
                return None;
            };
            let Value::Int(right_value) = right else {
                return None;
            };
            left = Value::Int(self.check_range(match op {
                "+" => left_value.checked_add(right_value)?,
                _ => left_value.checked_sub(right_value)?,
            })?);
        }
    }

    fn parse_multiplicative(&mut self) -> Option<Value> {
        let mut left = self.parse_unary()?;
        loop {
            let op = match self.peek_symbol() {
                Some("*") => "*",
                Some("/") => "/",
                Some("%") => "%",
                _ => return Some(left),
            };
            self.position += 1;
            let right = self.parse_unary()?;
            let Value::Int(left_value) = left else {
                return None;
            };
            let Value::Int(right_value) = right else {
                return None;
            };
            left = Value::Int(
                self.check_range(match op {
                    "*" => left_value.checked_mul(right_value)?,
                    "/" => left_value.checked_div(right_value)?,
                    // `MIN % -1` overflows (and panics) in the operand's own
                    // width even though it folds to `0` here (#14950 review).
                    _ => left_value
                        .checked_rem(right_value)
                        .filter(|_| right_value != -1)?,
                })?,
            );
        }
    }

    fn parse_unary(&mut self) -> Option<Value> {
        if self.eat_symbol("-") {
            let Value::Int(value) = self.parse_unary()? else {
                return None;
            };
            return Some(Value::Int(self.check_range(value.checked_neg()?)?));
        }
        if self.eat_symbol("!") {
            let value = self.parse_unary()?;
            return Some(Value::Bool(!bool_value(value)?));
        }
        let mut value = self.parse_primary()?;
        while self.eat_symbol(".") {
            value = self.parse_integer_method(value)?;
        }
        Some(value)
    }

    /// `.pow(n)`, `.min(n)` or `.max(n)` on an integer value: the only
    /// methods the fold evaluates. Their receivers are integers by
    /// construction (every bound name and literal is one), so the std
    /// integer methods are the ones that run.
    fn parse_integer_method(&mut self, receiver: Value) -> Option<Value> {
        let Value::Int(receiver) = receiver else {
            return None;
        };
        let name = self.peek_ident()?.to_string();
        self.position += 1;
        self.expect_symbol("(")?;
        let Value::Int(argument) = self.parse_expression()? else {
            return None;
        };
        let upper = if name == "clamp" {
            self.expect_symbol(",")?;
            let Value::Int(upper) = self.parse_expression()? else {
                return None;
            };
            Some(upper)
        } else {
            None
        };
        self.expect_symbol(")")?;
        // The saturating forms clamp at the receiver's own range, known only
        // when every parameter and the return type share one integer type.
        let value = match name.as_str() {
            "pow" => receiver.checked_pow(u32::try_from(argument).ok()?)?,
            "min" => receiver.min(argument),
            "max" => receiver.max(argument),
            // `clamp` panics when the bounds are inverted.
            "clamp" => {
                let upper = upper?;
                if argument > upper {
                    return None;
                }
                receiver.clamp(argument, upper)
            }
            "saturating_add" | "saturating_sub" => {
                let (low, high) = self.uniform?;
                let exact = if name == "saturating_add" {
                    receiver.checked_add(argument)?
                } else {
                    receiver.checked_sub(argument)?
                };
                exact.clamp(low, high)
            }
            _ => return None,
        };
        Some(Value::Int(self.check_range(value)?))
    }

    fn parse_primary(&mut self) -> Option<Value> {
        match self.tokens.get(self.position) {
            Some(Token::Symbol("(")) => {
                self.position += 1;
                let value = self.parse_expression()?;
                self.expect_symbol(")")?;
                Some(value)
            }
            Some(Token::Symbol("{")) => self.parse_block_value(),
            // Keywords lex as identifiers: `if` opens the fold's only
            // control form.
            Some(Token::Ident(name)) if name == "if" => {
                self.position += 1;
                self.parse_if_tail()
            }
            Some(Token::Int(value)) => {
                let value = *value;
                self.position += 1;
                Some(Value::Int(value))
            }
            Some(Token::Ident(name)) => {
                let name = name.clone();
                self.position += 1;
                match name.as_str() {
                    "true" => return Some(Value::Bool(true)),
                    "false" => return Some(Value::Bool(false)),
                    _ => {}
                }
                // Calls, method chains, paths and field access are outside
                // the fold's scope; only bound parameters evaluate.
                match self.peek_symbol() {
                    Some("(" | "::") => None,
                    _ => self
                        .environment
                        .get(&name)
                        .copied()
                        .map(Value::Int)
                        .or_else(|| {
                            self.bools
                                .and_then(|bools| bools.get(&name).copied())
                                .map(Value::Bool)
                        }),
                }
            }
            _ => None,
        }
    }

    /// The `if` keyword has been consumed; parse the condition, the taken
    /// block, and (when present) the `else` arm. An `if` without `else` is
    /// evaluable only when the condition folds true.
    fn parse_if_tail(&mut self) -> Option<Value> {
        let condition = bool_value(self.parse_expression()?)?;
        if condition {
            let taken = self.parse_block_value()?;
            // The untaken arm is consumed syntactically but never folded: a
            // division by zero or overflow the run would never reach must
            // not silence the fold (#6701 review).
            if self.peek_ident() == Some("else") {
                self.position += 1;
                if self.peek_ident() == Some("if") {
                    self.position += 1;
                    self.skip_if_tail_syntax()?;
                } else {
                    self.skip_balanced_braces()?;
                }
            }
            Some(taken)
        } else {
            // Skip the taken block syntactically, then evaluate the else
            // arm. An `if` without `else` is not evaluable when false.
            self.skip_balanced_braces()?;
            if self.peek_ident() != Some("else") {
                return None;
            }
            self.position += 1;
            let alternative = if self.peek_ident() == Some("if") {
                self.position += 1;
                self.parse_if_tail()?
            } else {
                self.parse_block_value()?
            };
            Some(alternative)
        }
    }

    /// Skips an `else if` chain syntactically (the `if` already consumed).
    fn skip_if_tail_syntax(&mut self) -> Option<()> {
        self.skip_or()?;
        self.skip_balanced_braces()?;
        if self.peek_ident() == Some("else") {
            self.position += 1;
            if self.peek_ident() == Some("if") {
                self.position += 1;
                self.skip_if_tail_syntax()?;
            } else {
                self.skip_balanced_braces()?;
            }
        }
        Some(())
    }
}

fn bool_value(value: Value) -> Option<bool> {
    match value {
        Value::Bool(value) => Some(value),
        Value::Int(_) => None,
    }
}

/// Fold a standalone expression (an assertion operand) with no bound names.
fn fold_expression(text: &str, environment: &BTreeMap<String, i128>) -> Option<i128> {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let tokens = tokenize(&masked)?;
    let mut parser = Parser {
        tokens: &tokens,
        position: 0,
        environment,
        bools: None,
        range: None,
        uniform: None,
    };
    let value = parser.parse_expression()?;
    if parser.position != tokens.len() {
        return None;
    }
    match value {
        Value::Int(value) => Some(value),
        Value::Bool(_) => None,
    }
}

/// Whether a branch-local return-value seam is statically reached by the
/// oracle's call (#14496). `None` when the seam is not the tail expression or
/// `return` statement of a single `if` branch of the owner, the oracle does not
/// name a bare owner call with literal arguments, the owner rebinds or mutates
/// a parameter, or a condition does not fold. `Some(false)` only when every
/// condition on the path folds and one of them is not the taken branch, so a
/// caller can withhold credit without guessing.
///
/// The call shape is the bare `owner(..)` form, read through a `let` the
/// assertion pins when there is one, or through a single-identifier wrapper
/// (`wrapper(owner(..))`, `owner(..).await`), matching the sibling
/// invisibility path. A wrapper that changes the arguments is not modelled
/// and keeps today's credit.
pub(super) fn seam_branch_reached_by_call(
    owner: &FunctionSummary,
    seam_expression: &str,
    seam_line: usize,
    oracle_text: &str,
    test: &TestSummary,
) -> Option<bool> {
    // The assertion may pin a local the call was bound to
    // (`let got = owner(..); assert_eq!(got, 50)`), so resolve the compared
    // operands through their `let` initializers before looking for the call.
    let call_arguments = single_compared_owner_call(owner, oracle_text, test, true)?;
    let mut values = Vec::with_capacity(call_arguments.len());
    for argument in &call_arguments {
        values.push(fold_expression(argument, &BTreeMap::new())?);
    }
    // #11738: the owner's branch structure is read once per owner text.
    let index = branch_index::owner_branch_index(owner.body.as_str());
    // The seam's own line, in the coordinates of the parsed body. `body` starts
    // at the owner's `fn` token, so body line 1 is `owner.start_line`. Matching
    // the seam's line is what tells two same-text occurrences apart: a sibling
    // `return` after the `if` is a different line, so it can neither stand in
    // for the seam's branch nor make the branch scan ambiguous (#14496 review).
    let seam_body_line = seam_line.checked_sub(owner.start_line)? + 1;
    index
        .as_ref()
        .as_ref()?
        .reached(values, seam_expression, seam_body_line)
}

/// The arguments of the one owner call among the assertion's compared
/// operands, read through a `let` the assertion pins when there is one.
/// `None` when no operand or more than one operand calls the owner, or when
/// an operand names an owner call neither parser resolves (`owner(50, 100) /
/// 2`), which leaves one compared value unknown (#14496 review). With
/// `through_wrapper`, a value-transparent single-identifier wrapper
/// (`wrapper(owner(..))`) counts too.
fn single_compared_owner_call(
    owner: &FunctionSummary,
    oracle_text: &str,
    test: &TestSummary,
    through_wrapper: bool,
) -> Option<Vec<String>> {
    single_compared_owner_call_in(owner, oracle_text, test.body.as_str(), through_wrapper)
}

/// [`single_compared_owner_call`] over a test body given as text.
fn single_compared_owner_call_in(
    owner: &FunctionSummary,
    oracle_text: &str,
    test_body: &str,
    through_wrapper: bool,
) -> Option<Vec<String>> {
    let operands = assertion_operands(oracle_text, test_body);
    let mut calls = Vec::new();
    for operand in &operands {
        let arguments = owner_call_arguments(&operand.text, &owner.name).or_else(|| {
            through_wrapper
                .then(|| wrapped_owner_call_arguments(&operand.text, &owner.name))
                .flatten()
        });
        match arguments {
            Some(arguments) => calls.push(arguments),
            None => {
                if super::named_call_open_paren_index(operand.text.trim(), &owner.name).is_some() {
                    return None;
                }
            }
        }
    }
    let [call_arguments] = <[Vec<String>; 1]>::try_from(calls).ok()?;
    Some(call_arguments)
}

/// #13037: whether the oracle's call statically runs the owner into the
/// branch whose tail returns the changed expression, so an exact pin of the
/// call's result is a pin of that expression's value. Strict where
/// [`seam_branch_reached_by_call`] keeps today's credit: every unreadable
/// shape is `false`.
///
/// It holds only when all of these do:
/// - one compared operand is a bare `owner(..)` call (no wrapper) whose
///   arguments are integer literals or `true`/`false`;
/// - the owner is a free function with plain parameters it never rebinds or
///   mutates;
/// - the seam is the tail of exactly one `if` branch, and that `if` chain is
///   the owner body's own tail, so the branch value is the returned value;
/// - every body statement before the tail is either an `if COND { .. }`
///   without `else` whose condition folds false, or `let NAME = EXPR;` whose
///   initializer folds (so it calls nothing and cannot exit), which binds
///   `NAME` for later conditions;
/// - every condition on the path folds, reading parameters, those bindings
///   and same-file integer constants (`constant` gives a declaration's
///   initializer text and its declared type), and selects the seam's branch;
/// - every folded integer fits every integer width the owner names (its
///   parameters, return type, annotations and literal suffixes), each read
///   constant's declared width, and `i32` (an unconstrained literal's type):
///   with overflow checks off the runtime wraps where the fold would not.
pub(in crate::analysis) fn return_seam_tail_reached_by_call(
    owner: &FunctionSummary,
    seam_expression: &str,
    seam_line: usize,
    oracle_text: &str,
    qualified_owner_path: Option<&str>,
    test: &TestSummary,
    constant: &dyn Fn(&str) -> Option<(String, String)>,
) -> bool {
    // `qualified_owner_path` is the one path the caller established as the
    // owner's own-crate spelling (`pkg::owner`). The assertion and the test
    // body are read with that path spelled bare, together, so a `let` the
    // assertion names is still found by the assertion's own position.
    let spelled = qualified_owner_path.and_then(|path| {
        let oracle = spell_path_bare(oracle_text, path, &owner.name);
        let body = spell_path_bare(test.body.as_str(), path, &owner.name);
        (oracle.is_some() || body.is_some()).then(|| {
            (
                oracle.unwrap_or_else(|| oracle_text.to_string()),
                body.unwrap_or_else(|| test.body.as_str().to_string()),
            )
        })
    });
    let (oracle_text, test_body) = match &spelled {
        Some((oracle, body)) => (oracle.as_str(), body.as_str()),
        None => (oracle_text, test.body.as_str()),
    };
    tail_reach(
        owner,
        seam_expression,
        seam_line,
        oracle_text,
        test_body,
        constant,
    )
    .unwrap_or(false)
}

/// `text` with every occurrence of `path` that is a whole path (not the tail
/// of a longer one such as `other::pkg::owner`, nor the head of another item
/// such as `pkg::owner_v2`) replaced by `name`. `None` when there is none.
fn spell_path_bare(text: &str, path: &str, name: &str) -> Option<String> {
    let continues_a_path = |ch: char| ch == ':' || ch == '_' || ch.is_alphanumeric();
    let mut bare = String::with_capacity(text.len());
    let mut rest = text;
    let mut rewrote = false;
    while let Some(at) = rest.find(path) {
        let after = &rest[at + path.len()..];
        let whole = !rest[..at].chars().next_back().is_some_and(continues_a_path)
            && !after.chars().next().is_some_and(continues_a_path);
        bare.push_str(&rest[..at]);
        bare.push_str(if whole { name } else { path });
        rewrote |= whole;
        rest = after;
    }
    bare.push_str(rest);
    rewrote.then_some(bare)
}

fn tail_reach(
    owner: &FunctionSummary,
    seam_expression: &str,
    seam_line: usize,
    oracle_text: &str,
    test_body: &str,
    constant: &dyn Fn(&str) -> Option<(String, String)>,
) -> Option<bool> {
    // Only an equality pins the value; `assert_ne!` excludes one value, and a
    // `debug_assert_eq!` is compiled out of a release test run.
    if equality_assertion_shape(oracle_text)?.0
        || oracle_text
            .trim_start()
            .trim_start_matches("::")
            .starts_with("debug_")
    {
        return None;
    }
    let call_arguments = single_compared_owner_call_in(owner, oracle_text, test_body, false)?;
    // The expected side must be a value the test fixes itself: an expected
    // value computed by calling code (`let expected = helper(..)`, where the
    // helper may call the owner) moves with the mutant (#14950 review).
    for operand in assertion_operands(oracle_text, test_body) {
        let text = operand.text.trim();
        if owner_call_arguments(text, &owner.name).is_none()
            && !matches!(text, "true" | "false")
            && fold_expression(text, &BTreeMap::new()).is_none()
        {
            return None;
        }
    }
    let parse = parse_clean_source_file(owner.body.as_str())?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    for ancestor in function.syntax().ancestors().skip(1) {
        if ast::Impl::can_cast(ancestor.kind())
            || ast::Trait::can_cast(ancestor.kind())
            || ast::Fn::can_cast(ancestor.kind())
        {
            return None;
        }
    }
    let param_list = function.param_list()?;
    if param_list.self_param().is_some() {
        return None;
    }
    let mut names = Vec::new();
    let mut types = Vec::new();
    for param in param_list.params() {
        let ast::Pat::IdentPat(ident) = param.pat()? else {
            return None;
        };
        if ident.pat().is_some() || ident.ref_token().is_some() || ident.mut_token().is_some() {
            return None;
        }
        names.push(ident.name()?.text().to_string());
        types.push(param.ty()?.syntax().text().to_string());
    }
    if names.len() != call_arguments.len() {
        return None;
    }
    let block = function.body()?;
    // A `#[cfg]` (or any attribute) in the body can drop or swap a statement
    // the fold would read, so an attributed body is not read. (A cfg twin of
    // the owner itself fails `callee_is_unique` upstream.)
    if block.syntax().text().to_string().contains("#[")
        || parameter_is_rebound_or_mutated(&block, &names, None)
    {
        return None;
    }
    let mut ints = BTreeMap::new();
    let mut bools = BTreeMap::new();
    // Every intermediate value must fit the narrowest integer width the
    // owner names anywhere, and `i32`: with overflow checks off the runtime
    // wraps where the fold would not (#14950 review).
    let range = named_integer_range(&function.syntax().text().to_string())?;
    // A type alias (`type Byte = u8;`) or any other named type could hide a
    // narrower width the scan above cannot see, so every type the owner
    // spells must be a primitive.
    if function
        .syntax()
        .descendants()
        .filter_map(ast::PathType::cast)
        .any(|path| {
            !matches!(
                path.syntax().text().to_string().trim(),
                "bool" | "u8" | "u16" | "u32" | "u64" | "i8" | "i16" | "i32" | "i64"
            )
        })
    {
        return None;
    }
    for ((name, ty), argument) in names.into_iter().zip(&types).zip(&call_arguments) {
        match (ty.trim(), argument.trim()) {
            ("bool", "true") => {
                bools.insert(name, true);
            }
            ("bool", "false") => {
                bools.insert(name, false);
            }
            (ty, text) => {
                let (low, high) = declared_integer_range(ty)?;
                let value = fold_expression(text, &BTreeMap::new())?;
                if !(low..=high).contains(&value) {
                    return None;
                }
                ints.insert(name, value);
            }
        }
    }
    let fold = |text: &str, ints: &BTreeMap<String, i128>, bools: &BTreeMap<String, bool>| {
        fold_typed(text, ints, bools, constant, Some(range))
    };
    // The seam is the tail of one branch of the `if` chain that is itself the
    // body's tail expression.
    let ast::Expr::IfExpr(tail_if) = block.tail_expr()? else {
        return None;
    };
    let target = normalized_expression(seam_expression);
    let body = owner.body.as_str();
    let seam_body_line = seam_line.checked_sub(owner.start_line)? + 1;
    let mut chain = Vec::new();
    let mut current = Some(tail_if);
    while let Some(if_expr) = current.take() {
        chain.push(if_expr.clone());
        if let Some(ast::ElseBranch::IfExpr(inner)) = if_expr.else_branch() {
            current = Some(inner);
        }
    }
    let branch_tail_is_seam = |block: &ast::BlockExpr| {
        block.statements().next().is_none()
            && block.tail_expr().is_some_and(|tail| {
                normalized_expression(&tail.syntax().text().to_string()) == target
                    && line_of_offset(body, usize::from(tail.syntax().text_range().start()))
                        == seam_body_line
            })
    };
    // (index in the chain, taken through `then`) for the seam's branch.
    let mut seam_branch = None;
    for (position, if_expr) in chain.iter().enumerate() {
        if if_expr
            .then_branch()
            .is_some_and(|then| branch_tail_is_seam(&then))
            && seam_branch.replace((position, true)).is_some()
        {
            return None;
        }
        if let Some(ast::ElseBranch::Block(else_block)) = if_expr.else_branch()
            && branch_tail_is_seam(&else_block)
            && seam_branch.replace((position, false)).is_some()
        {
            return None;
        }
    }
    let (seam_position, through_then) = seam_branch?;
    // Statements before the tail: folded in order, each binding what it lets.
    for statement in block.statements() {
        match statement {
            ast::Stmt::LetStmt(let_stmt) => {
                let ast::Pat::IdentPat(ident) = let_stmt.pat()? else {
                    return None;
                };
                if ident.pat().is_some()
                    || ident.mut_token().is_some()
                    || let_stmt.let_else().is_some()
                {
                    return None;
                }
                let name = ident.name()?.text().to_string();
                let text = let_stmt.initializer()?.syntax().text().to_string();
                match fold(&text, &ints, &bools)? {
                    Value::Int(value) => {
                        bools.remove(&name);
                        ints.insert(name, value);
                    }
                    Value::Bool(value) => {
                        ints.remove(&name);
                        bools.insert(name, value);
                    }
                }
            }
            ast::Stmt::ExprStmt(expr_stmt) => {
                let ast::Expr::IfExpr(guard) = expr_stmt.expr()? else {
                    return None;
                };
                if guard.else_branch().is_some() {
                    return None;
                }
                let condition = guard.condition()?.syntax().text().to_string();
                if bool_value(fold(&condition, &ints, &bools)?)? {
                    return None;
                }
            }
            ast::Stmt::Item(_) => return None,
        }
    }
    // The chain's conditions before the seam's branch are not taken; its own
    // is taken (`then`) or not taken (the final `else`).
    for (position, if_expr) in chain.iter().enumerate().take(seam_position + 1) {
        let condition = if_expr.condition()?.syntax().text().to_string();
        let value = bool_value(fold(&condition, &ints, &bools)?)?;
        let expected = position == seam_position && through_then;
        if value != expected {
            return Some(false);
        }
    }
    Some(true)
}

/// Fold `text` with integer and `bool` bindings, resolving any other
/// SCREAMING_CASE name through `constant`, with every integer held to
/// `range`.
fn fold_typed(
    text: &str,
    ints: &BTreeMap<String, i128>,
    bools: &BTreeMap<String, bool>,
    constant: &dyn Fn(&str) -> Option<(String, String)>,
    range: Option<(i128, i128)>,
) -> Option<Value> {
    let mut environment = ints.clone();
    let range = bind_constants(text, ints, bools, constant, &mut environment, range)?;
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let tokens = tokenize(&masked)?;
    let mut parser = Parser {
        tokens: &tokens,
        position: 0,
        environment: &environment,
        bools: Some(bools),
        range,
        uniform: None,
    };
    let value = parser.parse_expression()?;
    (parser.position == tokens.len()).then_some(value)
}

/// Bind each unbound SCREAMING_CASE identifier in `text` to its constant
/// value, narrowing `range` to each constant's declared width. `None` when
/// one does not resolve or its type is not a known integer width.
fn bind_constants(
    text: &str,
    ints: &BTreeMap<String, i128>,
    bools: &BTreeMap<String, bool>,
    constant: &dyn Fn(&str) -> Option<(String, String)>,
    environment: &mut BTreeMap<String, i128>,
    mut range: Option<(i128, i128)>,
) -> Option<Option<(i128, i128)>> {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    for word in masked.split(|ch: char| !(ch.is_alphanumeric() || ch == '_')) {
        let screaming = word
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_uppercase())
            && word
                .chars()
                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_');
        if screaming && !ints.contains_key(word) && !bools.contains_key(word) {
            let (initializer, ty) = constant(word)?;
            let (low, high) = declared_integer_range(&ty)?;
            let value = fold_expression(&initializer, &BTreeMap::new())?;
            if !(low..=high).contains(&value) {
                return None;
            }
            range = range.map(|(lo, hi)| (lo.max(low), hi.min(high)));
            environment.insert(word.to_string(), value);
        }
    }
    Some(range)
}

/// The intersection of `i32` (an unconstrained integer literal's type) with
/// every integer width `function_text` names, as a type or a literal suffix.
/// `None` when it names a width the fold cannot bound (`usize`, `isize`,
/// `u128`, `i128`).
fn named_integer_range(function_text: &str) -> Option<(i128, i128)> {
    const WIDTHS: [&str; 12] = [
        "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
    ];
    let masked = crate::analysis::extract::mask_comments_and_strings(function_text);
    let mut range = (i128::from(i32::MIN), i128::from(i32::MAX));
    for word in masked.split(|ch: char| !(ch.is_alphanumeric() || ch == '_')) {
        for width in WIDTHS {
            let names_width = word == width
                || (word.starts_with(|ch: char| ch.is_ascii_digit()) && word.ends_with(width));
            if names_width {
                let (low, high) = declared_integer_range(width)?;
                range = (range.0.max(low), range.1.min(high));
            }
        }
    }
    Some(range)
}

/// Whether the owner body rebinds or mutates one of `names` anywhere, which
/// makes the call-argument environment stale for the condition fold.
///
/// With `seam`, a `let` statement whose enclosing block neither holds the
/// seam's `if` nor sits inside a condition on its path is out of scope for
/// every condition the fold reads, so it does not count (#14569). Assignments
/// and mutable borrows count wherever they are: they outlive their block.
fn parameter_is_rebound_or_mutated(
    block: &ast::BlockExpr,
    names: &[String],
    seam: Option<&ast::IfExpr>,
) -> bool {
    let targets = |name: &str| names.iter().any(|candidate| candidate == name);
    let seam_range = seam.map(|if_expr| if_expr.syntax().text_range());
    let path_conditions: Vec<_> = seam
        .map(|if_expr| {
            if_expr
                .syntax()
                .ancestors()
                .filter_map(ast::IfExpr::cast)
                .filter_map(|ancestor| ancestor.condition())
                .map(|condition| condition.syntax().text_range())
                .collect()
        })
        .unwrap_or_default();
    let out_of_seam_scope = |let_stmt: &ast::LetStmt| {
        let Some(seam_range) = seam_range else {
            return false;
        };
        let Some(scope) = let_stmt
            .syntax()
            .ancestors()
            .skip(1)
            .find_map(ast::BlockExpr::cast)
        else {
            return false;
        };
        let scope = scope.syntax().text_range();
        // Touching ranges do not overlap: a block that ends where the seam's
        // `if` starts holds none of it.
        let overlaps = |left: ra_ap_syntax::TextRange, right: ra_ap_syntax::TextRange| {
            left.start() < right.end() && right.start() < left.end()
        };
        !overlaps(scope, seam_range)
            && !path_conditions
                .iter()
                .any(|condition| overlaps(*condition, scope))
    };
    // Every identifier a pattern binds, not only a top-level `IdentPat`:
    // `let (amount,) = (-amount,);` and `for (amount, _) in ..` rebind the
    // parameter too (#14496 review).
    let pattern_binds_target = |pattern: Option<ast::Pat>| {
        pattern.is_some_and(|pattern| {
            pattern
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast)
                .filter_map(|ident| ident.name())
                .any(|name| targets(name.text()))
        })
    };
    block.syntax().descendants().any(|node| {
        if let Some(let_stmt) = ast::LetStmt::cast(node.clone()) {
            return !out_of_seam_scope(&let_stmt) && pattern_binds_target(let_stmt.pat());
        }
        if let Some(for_expr) = ast::ForExpr::cast(node.clone()) {
            return pattern_binds_target(for_expr.pat());
        }
        // An `if let` / `while let` binding shadows the parameter for the
        // block it guards, so the call-argument environment is stale there
        // (#14496 review).
        if let Some(let_expr) = ast::LetExpr::cast(node.clone()) {
            return pattern_binds_target(let_expr.pat());
        }
        // A mutable borrow hands out an alias the assignment scan cannot see,
        // so `let slot = &mut amount; *slot = -*slot;` changed the value the
        // condition reads (#14496 review).
        if let Some(ref_expr) = ast::RefExpr::cast(node.clone())
            && ref_expr.mut_token().is_some()
        {
            return ref_expr.expr().is_some_and(|expr| {
                expr.syntax()
                    .descendants()
                    .filter_map(ast::NameRef::cast)
                    .any(|name| targets(name.text()))
            });
        }
        if let Some(binary) = ast::BinExpr::cast(node)
            && matches!(binary.op_kind(), Some(ast::BinaryOp::Assignment { .. }))
            && let Some(lhs) = binary.lhs()
        {
            return lhs
                .syntax()
                .descendants()
                .filter_map(ast::NameRef::cast)
                .any(|name| targets(name.text()));
        }
        false
    })
}

/// 1-based line of `offset` in `text`, the same coordinates the parsed body
/// uses. The body is a fresh parse of `owner.body`, so its offsets are not the
/// file's; counting newlines in the body text is what maps a seam's file line
/// onto a node in that parse.
fn line_of_offset(text: &str, offset: usize) -> usize {
    text.as_bytes().get(..offset).map_or(1, |prefix| {
        prefix.iter().filter(|byte| **byte == b'\n').count() + 1
    })
}

/// Whitespace- and trailing-semicolon-insensitive spelling of one expression,
/// so a seam's recorded text matches the parser's statement or tail text.
fn normalized_expression(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>()
        .trim_end_matches(';')
        .to_string()
}

/// Fold one `if` condition with the call's literal argument bindings.
fn fold_condition(text: &str, environment: &BTreeMap<String, i128>) -> Option<bool> {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let tokens = tokenize(&masked)?;
    let mut parser = Parser {
        tokens: &tokens,
        position: 0,
        environment,
        bools: None,
        range: None,
        uniform: None,
    };
    let value = parser.parse_expression()?;
    if parser.position != tokens.len() {
        return None;
    }
    bool_value(value)
}

/// Fold a `{ .. }` block with `environment` as the parameter bindings and
/// `range` as the return type's declared width or, for a `bool`-valued fold,
/// the parameters' shared operand width (no width when `None`).
fn fold_block(
    tokens: &[Token],
    environment: &BTreeMap<String, i128>,
    range: Option<(i128, i128)>,
    uniform: Option<(i128, i128)>,
) -> Option<Value> {
    let mut parser = Parser {
        tokens,
        position: 0,
        environment,
        bools: None,
        range,
        uniform,
    };
    let value = parser.parse_block_value()?;
    if parser.position != tokens.len() {
        return None;
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};

    #[test]
    fn equality_shape_memo_returns_what_a_fresh_shape_would() {
        let texts = [
            "assert_eq!(discounted_total(1, 2)\n, 3\n)",
            "assert_ne!(discounted_total(1, 2)\n, 4\n)",
            "debug_assert_eq!(f(1)\n, 1\n)",
            "assert!(flag)",
            "assert_eq!(discounted_total(1, 2)\n, 3\n)",
        ];
        for text in texts {
            let fresh = equality_assertion_shape_uncached(text);
            assert_eq!(equality_assertion_shape(text), fresh, "first ask: {text}");
            assert_eq!(equality_assertion_shape(text), fresh, "memo hit: {text}");
        }
        assert!(
            equality_assertion_shape("assert!(flag)").is_none(),
            "a non-equality assertion stays not an equality shape"
        );
        assert_eq!(
            equality_assertion_shape("assert_ne!(f(1)\n, 2\n)").map(|shape| shape.0),
            Some(true),
            "the assert_ne family keeps its inequality flag through the memo"
        );
    }

    #[test]
    fn equality_shape_memo_answers_a_repeat_from_the_memo() {
        // A planted entry no fresh computation could produce proves the
        // second ask reads the memo instead of recomputing the shape.
        let text = "assert_eq!(memo_probe(1)\n, 2\n)";
        let planted: EqualityShape = Some((true, vec!["planted".to_string()]));
        assert_ne!(equality_assertion_shape_uncached(text), planted);
        EQUALITY_SHAPE_MEMO
            .with(|memo| memo.borrow_mut().insert(text.to_string(), planted.clone()));
        assert_eq!(equality_assertion_shape(text), planted);
        let entries = EQUALITY_SHAPE_MEMO.with(|memo| memo.borrow().len());
        assert_eq!(equality_assertion_shape(text), planted);
        assert_eq!(
            EQUALITY_SHAPE_MEMO.with(|memo| memo.borrow().len()),
            entries,
            "a hit must not add an entry"
        );
    }

    fn verdict_for_owner(owner: &str, assertion: &str) -> Result<ExactValueVerdict, String> {
        let adapter = RaRustSyntaxAdapter;
        let facts = adapter
            .summarize_file(std::path::Path::new("src/lib.rs"), &format!("{owner}\n"))
            .map_err(|error| format!("owner source summarizes: {error}"))?;
        let owner = facts
            .functions
            .iter()
            .find(|function| function.name == "discounted_total")
            .ok_or("owner function is indexed")?;
        Ok(exact_value_assertion_verdict(Some(owner), assertion, false))
    }

    const BOUNDARY_OWNER: &str = r#"
pub fn discounted_total(amount_cents: u64, discount_threshold_cents: u64) -> u64 {
    if amount_cents >= discount_threshold_cents {
        amount_cents * 70 / 100
    } else {
        amount_cents
    }
}
"#;

    #[test]
    fn wrongval_assertion_of_the_mutants_value_is_contradicted() -> Result<(), String> {
        let verdict = verdict_for_owner(
            BOUNDARY_OWNER,
            "assert_eq!(discounted_total(5_000, 5_000), 5_000);",
        );
        assert_eq!(
            verdict?,
            ExactValueVerdict::Contradicted {
                expected: "5_000".to_string(),
                evaluated: 3_500,
            }
        );
        Ok(())
    }

    /// #15277 review: a turbofish call is the same owner call, so a wrong
    /// literal through it is contradicted, not left not evaluable (which
    /// kept a statically wrong pin at full strength).
    #[test]
    fn wrongval_assertion_through_a_turbofish_call_is_contradicted() -> Result<(), String> {
        let generic_owner = BOUNDARY_OWNER.replace("discounted_total(", "discounted_total<T>(");
        let verdict = verdict_for_owner(
            &generic_owner,
            "assert_eq!(discounted_total::<u8>(5_000, 5_000), 5_000);",
        );
        assert_eq!(
            verdict?,
            ExactValueVerdict::Contradicted {
                expected: "5_000".to_string(),
                evaluated: 3_500,
            }
        );
        let consistent = verdict_for_owner(
            &generic_owner,
            "assert_eq!(discounted_total::<u8>(5_000, 5_000), 3_500);",
        );
        assert_eq!(consistent?, ExactValueVerdict::Consistent);
        Ok(())
    }

    #[test]
    fn correct_boundary_literal_is_consistent() -> Result<(), String> {
        let verdict = verdict_for_owner(
            BOUNDARY_OWNER,
            "assert_eq!(discounted_total(5_000, 5_000), 3_500);",
        );
        assert_eq!(verdict?, ExactValueVerdict::Consistent);
        Ok(())
    }

    #[test]
    fn non_boundary_literal_is_consistent() -> Result<(), String> {
        let verdict = verdict_for_owner(
            BOUNDARY_OWNER,
            "assert_eq!(discounted_total(1_000, 5_000), 1_000);",
        );
        assert_eq!(verdict?, ExactValueVerdict::Consistent);
        Ok(())
    }

    #[test]
    fn non_literal_expected_value_is_not_evaluable() -> Result<(), String> {
        let verdict = verdict_for_owner(
            BOUNDARY_OWNER,
            "assert_eq!(discounted_total(5_000, 5_000), expected_total());",
        );
        assert_eq!(verdict?, ExactValueVerdict::NotEvaluable);
        Ok(())
    }

    #[test]
    fn non_literal_call_argument_is_not_evaluable() -> Result<(), String> {
        let verdict = verdict_for_owner(
            BOUNDARY_OWNER,
            "assert_eq!(discounted_total(amount, 5_000), 3_500);",
        );
        assert_eq!(verdict?, ExactValueVerdict::NotEvaluable);
        Ok(())
    }

    #[test]
    fn qualified_owner_path_call_is_not_evaluable() -> Result<(), String> {
        // A qualified path may name a same-named function in another module;
        // the assertion alone cannot resolve it to the seam owner, so the
        // fold stays silent instead of contradicting against the wrong body.
        let verdict = verdict_for_owner(
            BOUNDARY_OWNER,
            "assert_eq!(crate::discounted_total(5_000, 5_000), 5_000);",
        )?;
        assert_eq!(verdict, ExactValueVerdict::NotEvaluable);
        Ok(())
    }

    #[test]
    fn owner_that_calls_another_function_is_not_evaluable() -> Result<(), String> {
        let owner = r#"
pub fn discounted_total(amount_cents: u64, discount_threshold_cents: u64) -> u64 {
    if amount_cents >= discount_threshold_cents {
        discount_factor(amount_cents)
    } else {
        amount_cents
    }
}
fn discount_factor(amount_cents: u64) -> u64 { amount_cents * 70 / 100 }
"#;
        let verdict =
            verdict_for_owner(owner, "assert_eq!(discounted_total(5_000, 5_000), 5_000);")?;
        assert_eq!(verdict, ExactValueVerdict::NotEvaluable);
        Ok(())
    }

    #[test]
    fn method_owner_is_not_evaluable() -> Result<(), String> {
        let owner = r#"
pub struct Pricing { pub threshold: u64 }
impl Pricing {
    pub fn discounted_total(&self, amount_cents: u64) -> u64 {
        if amount_cents >= self.threshold {
            amount_cents * 70 / 100
        } else {
            amount_cents
        }
    }
}
"#;
        let verdict =
            verdict_for_owner(owner, "assert_eq!(discounted_total(5_000, 5_000), 5_000);")?;
        assert_eq!(verdict, ExactValueVerdict::NotEvaluable);
        Ok(())
    }

    #[test]
    fn transformed_owner_result_is_not_evaluable() -> Result<(), String> {
        // A method or arithmetic on the call's result asserts a value the
        // owner fold never computed; the fold must stay silent rather than
        // contradict a passing assertion.
        for assertion in [
            "assert_eq!(discounted_total(5_000, 5_000).max(3_500), 3_500);",
            "assert_eq!(discounted_total(5_000, 5_000) - 500, 3_000);",
        ] {
            assert_eq!(
                verdict_for_owner(BOUNDARY_OWNER, assertion)?,
                ExactValueVerdict::NotEvaluable,
                "{assertion}"
            );
        }
        Ok(())
    }

    #[test]
    fn method_call_operand_is_not_evaluable() -> Result<(), String> {
        let verdict = verdict_for_owner(
            BOUNDARY_OWNER,
            "assert_eq!(order.discounted_total(5_000, 5_000), 5_000);",
        );
        assert_eq!(verdict?, ExactValueVerdict::NotEvaluable);
        Ok(())
    }

    #[test]
    fn wrong_assert_ne_is_contradicted_and_correct_ne_is_consistent() -> Result<(), String> {
        let wrong = verdict_for_owner(
            BOUNDARY_OWNER,
            "assert_ne!(discounted_total(5_000, 5_000), 3_500);",
        );
        assert_eq!(
            wrong?,
            ExactValueVerdict::Contradicted {
                expected: "3_500".to_string(),
                evaluated: 3_500,
            }
        );
        let correct = verdict_for_owner(
            BOUNDARY_OWNER,
            "assert_ne!(discounted_total(5_000, 5_000), 5_000);",
        );
        assert_eq!(correct?, ExactValueVerdict::Consistent);
        Ok(())
    }

    #[test]
    fn contradiction_summary_names_both_values() {
        let summary = contradiction_summary("5_000", 3_500);
        assert!(
            summary.contains("5_000") && summary.contains("3500"),
            "{summary}"
        );
        assert!(
            summary.contains("contradicts static evaluation"),
            "{summary}"
        );
    }

    #[test]
    fn else_if_chain_folds() -> Result<(), String> {
        let owner = r#"
pub fn discounted_total(amount_cents: u64, discount_threshold_cents: u64) -> u64 {
    if amount_cents >= discount_threshold_cents {
        amount_cents * 70 / 100
    } else if amount_cents >= discount_threshold_cents / 2 {
        amount_cents * 90 / 100
    } else {
        amount_cents
    }
}
"#;
        // 3_000 < 5_000 takes the else-if arm (3_000 >= 5_000 / 2), which
        // folds to 3_000 * 90 / 100 = 2_700.
        let contradicted =
            verdict_for_owner(owner, "assert_eq!(discounted_total(3_000, 5_000), 3_000)?;");
        assert_eq!(
            contradicted?,
            ExactValueVerdict::Contradicted {
                expected: "3_000".to_string(),
                evaluated: 2_700,
            }
        );
        let consistent =
            verdict_for_owner(owner, "assert_eq!(discounted_total(3_000, 5_000), 2_700)?;");
        assert_eq!(consistent?, ExactValueVerdict::Consistent);
        Ok(())
    }

    #[test]
    fn negative_and_suffixed_literals_fold() -> Result<(), String> {
        let owner = r#"
pub fn discounted_total(amount_cents: i64, discount_threshold_cents: i64) -> i64 {
    if amount_cents >= discount_threshold_cents {
        -amount_cents + 10i64
    } else {
        amount_cents
    }
}
"#;
        // -30 >= -100 takes the discounted arm: -(-30) + 10 = 40.
        let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(-30, -100), 40)?;");
        assert_eq!(verdict?, ExactValueVerdict::Consistent);
        let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(-30, -100), -40)?;");
        assert_eq!(
            verdict?,
            ExactValueVerdict::Contradicted {
                expected: "-40".to_string(),
                evaluated: 40,
            }
        );
        Ok(())
    }

    #[test]
    fn division_by_zero_is_not_evaluable() -> Result<(), String> {
        let owner = r#"
pub fn discounted_total(amount_cents: u64, discount_threshold_cents: u64) -> u64 {
    if amount_cents >= discount_threshold_cents {
        amount_cents / discount_threshold_cents
    } else {
        amount_cents
    }
}
"#;
        let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(10, 0), 0)?;");
        assert_eq!(verdict?, ExactValueVerdict::NotEvaluable);
        Ok(())
    }

    #[test]
    fn debug_equality_macros_folds_like_plain_equality() -> Result<(), String> {
        let wrong = verdict_for_owner(
            BOUNDARY_OWNER,
            "debug_assert_eq!(discounted_total(5_000, 5_000), 5_000);",
        )?;
        assert!(matches!(wrong, ExactValueVerdict::Contradicted { .. }));
        let correct = verdict_for_owner(
            BOUNDARY_OWNER,
            "debug_assert_eq!(discounted_total(5_000, 5_000), 3_500);",
        )?;
        assert_eq!(correct, ExactValueVerdict::Consistent);
        let wrong_ne = verdict_for_owner(
            BOUNDARY_OWNER,
            "debug_assert_ne!(discounted_total(5_000, 5_000), 3_500);",
        )?;
        assert!(matches!(wrong_ne, ExactValueVerdict::Contradicted { .. }));
        Ok(())
    }

    #[test]
    fn declared_width_overflow_is_not_evaluable() -> Result<(), String> {
        // `fn next(x: u8) -> u8 { x + 1 }` at 255 wraps in release builds;
        // the mathematical fold (256) does not describe a value the owner
        // can return, so the pair stays not evaluable instead of
        // contradicting a passing wrapping assertion.
        let owner = "pub fn next(x: u8) -> u8 { x + 1 }";
        let adapter = RaRustSyntaxAdapter;
        let facts = adapter
            .summarize_file(
                std::path::Path::new("src/lib.rs"),
                &format!(
                    "{owner}
"
                ),
            )
            .map_err(|error| format!("owner source summarizes: {error}"))?;
        let owner_fn = facts
            .functions
            .iter()
            .find(|function| function.name == "next")
            .ok_or("owner function is indexed")?;
        let verdict =
            exact_value_assertion_verdict(Some(owner_fn), "assert_eq!(next(255), 0);", false);
        assert_eq!(verdict, ExactValueVerdict::NotEvaluable);
        // A value outside the declared width cannot be returned at all, so
        // an assertion pinning one stays not evaluable too.
        let verdict =
            exact_value_assertion_verdict(Some(owner_fn), "assert_eq!(next(255), 256);", false);
        assert_eq!(verdict, ExactValueVerdict::NotEvaluable);
        // Inside the declared width the same shape folds normally.
        let verdict =
            exact_value_assertion_verdict(Some(owner_fn), "assert_eq!(next(2), 3);", false);
        assert_eq!(verdict, ExactValueVerdict::Consistent);
        let verdict =
            exact_value_assertion_verdict(Some(owner_fn), "assert_eq!(next(2), 4);", false);
        assert!(matches!(verdict, ExactValueVerdict::Contradicted { .. }));
        Ok(())
    }

    #[test]
    fn untaken_branches_do_not_silence_the_fold() -> Result<(), String> {
        // `if x == 0 { 0 } else { 10 / x }` at 0 never reaches the
        // division; the fold evaluates only the selected branch, so the
        // baseline-failing assert is contradicted instead of keeping its
        // strong credit behind an undefined untaken arm (#6701 review).
        let owner = r#"
pub fn discounted_total(amount_cents: i64, discount_threshold_cents: i64) -> i64 {
    if amount_cents == 0 {
        0
    } else {
        10 / amount_cents
    }
}
"#;
        let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(0, 5), 1);")?;
        assert!(matches!(verdict, ExactValueVerdict::Contradicted { .. }));
        // The guard branch itself is honored: at 5 the division runs (2).
        let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(5, 5), 3);")?;
        assert!(matches!(verdict, ExactValueVerdict::Contradicted { .. }));
        let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(5, 5), 2);")?;
        assert_eq!(verdict, ExactValueVerdict::Consistent);
        Ok(())
    }

    #[test]
    fn short_circuit_operands_skip_undefined_sides() -> Result<(), String> {
        // `x != 0 && 10 / x > 1` at 0 short-circuits before the division.
        let owner = r#"
pub fn discounted_total(amount_cents: i64, discount_threshold_cents: i64) -> i64 {
    if amount_cents != 0 && 10 / amount_cents > 1 {
        10 / amount_cents
    } else {
        0
    }
}
"#;
        let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(0, 5), 1);")?;
        assert!(matches!(verdict, ExactValueVerdict::Contradicted { .. }));
        let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(0, 5), 0);")?;
        assert_eq!(verdict, ExactValueVerdict::Consistent);
        Ok(())
    }

    #[test]
    fn local_shadow_of_the_owner_name_is_not_evaluable() -> Result<(), String> {
        // A `let` binding of the owner's name shadows the crate function;
        // the bare-name fold must stay silent instead of folding against a
        // body the assertion never called (#6701 review).
        let source = r#"
pub fn discounted_total(amount_cents: u64, discount_threshold_cents: u64) -> u64 {
    if amount_cents >= discount_threshold_cents {
        amount_cents * 70 / 100
    } else {
        amount_cents
    }
}
#[cfg(test)]
mod tests {
    use super::discounted_total;
    #[test]
    fn boundary_uses_a_shadow() {
        let discounted_total = |a: u64, b: u64| a;
        assert_eq!(discounted_total(5_000, 5_000), 5_000);
    }
}
"#;
        let adapter = RaRustSyntaxAdapter;
        let facts = adapter
            .summarize_file(std::path::Path::new("src/lib.rs"), source)
            .map_err(|error| format!("source summarizes: {error}"))?;
        let owner = facts
            .functions
            .iter()
            .find(|function| function.name == "discounted_total")
            .ok_or("owner function is indexed")?;
        let test = facts
            .tests
            .iter()
            .find(|test| test.name == "boundary_uses_a_shadow")
            .ok_or("shadowing test is indexed")?;
        let index = RustIndex::default();
        let assertion = test
            .assertions
            .iter()
            .find(|oracle| oracle.text.contains("assert_eq!"))
            .ok_or("the shadow test carries an equality assertion")?;
        assert!(bare_owner_call_is_shadowed(
            test,
            owner,
            &assertion.text,
            &index
        ));
        let verdict = exact_value_assertion_verdict(Some(owner), &assertion.text, true);
        assert_eq!(verdict, ExactValueVerdict::NotEvaluable);
        Ok(())
    }

    #[test]
    fn a_same_name_item_in_the_body_shadows_the_bare_name_fold() -> Result<(), String> {
        // A nested `fn` with the owner's name and an explicit same-name
        // import are other items (#10162): the bare-name fold must stay
        // silent instead of folding a rival's call against the owner's body.
        // A glob import binds nothing the fold names, so it stays readable.
        let source = r#"
pub fn discounted_total(amount_cents: u64, discount_threshold_cents: u64) -> u64 {
    if amount_cents >= discount_threshold_cents {
        amount_cents * 70 / 100
    } else {
        amount_cents
    }
}
pub mod other {
    pub fn discounted_total(amount_cents: u64, discount_threshold_cents: u64) -> u64 {
        amount_cents
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_fn_shadow() {
        {
            fn discounted_total(a: u64, b: u64) -> u64 {
                b
            }
            assert_eq!(discounted_total(5_000, 5_000), 5_000);
        }
    }

    #[test]
    fn rival_import_shadow() {
        use super::other::discounted_total;
        assert_eq!(discounted_total(5_000, 5_000), 5_000);
    }

    #[test]
    fn glob_import_keeps_the_owner_readable() {
        assert_eq!(discounted_total(5_000, 5_000), 5_000);
    }
}
"#;
        let adapter = RaRustSyntaxAdapter;
        let facts = adapter
            .summarize_file(std::path::Path::new("src/lib.rs"), source)
            .map_err(|error| format!("source summarizes: {error}"))?;
        let index = RustIndex::default();
        let owner = facts
            .functions
            .iter()
            .find(|function| {
                function.name == "discounted_total"
                    && function.file == std::path::Path::new("src/lib.rs")
            })
            .ok_or("owner function is indexed")?
            .clone();
        let shadowed = |name: &str, oracle: &str| {
            let test = facts
                .tests
                .iter()
                .find(|test| test.name == name)
                .ok_or_else(|| format!("{name} is indexed"))?;
            Ok::<bool, String>(bare_owner_call_is_shadowed(test, &owner, oracle, &index))
        };
        let oracle = "assert_eq!(discounted_total(5_000, 5_000), 5_000);";
        assert!(
            shadowed("nested_fn_shadow", oracle)?,
            "nested fn must shadow"
        );
        assert!(
            !shadowed("glob_import_keeps_the_owner_readable", oracle)?,
            "a glob import must not shadow"
        );
        // A rival import's other-definition reading runs through the shared
        // call-identity resolver; that pairing is pinned end-to-end by
        // `a_nested_scope_shadow_does_not_hide_an_outer_owner_value` in the
        // indirect_owner_limit public-API controls.
        Ok(())
    }

    #[test]
    fn an_assertion_that_does_not_name_the_owner_pays_no_body_work() -> Result<(), String> {
        // Most oracles of a naming test never spell the owner; they answer `None`
        // from the short anchor alone, with no prefilter ask (#13577).
        let source = "pub fn discounted_total(a: u64, b: u64) -> u64 {\n    a + b\n}\n#[cfg(test)]\nmod tests {\n    use super::discounted_total;\n    #[test]\n    fn case() {\n        assert_eq!(discounted_total(1, 2), 3);\n        assert_eq!(other_total(1, 2), 3);\n        assert_eq!(discounted_total_extra(1, 2), 3);\n    }\n}\n";
        let facts = RaRustSyntaxAdapter
            .summarize_file(std::path::Path::new("src/lib.rs"), source)
            .map_err(|error| format!("source summarizes: {error}"))?;
        let owner = facts
            .functions
            .iter()
            .find(|function| function.name == "discounted_total")
            .ok_or("owner function is indexed")?;
        let test = facts
            .tests
            .iter()
            .find(|test| test.name == "case")
            .ok_or("test is indexed")?;
        let index = RustIndex::default();
        let asks = crate::analysis::classify::owner_item_ask_count();
        for oracle in [
            "assert_eq!(other_total(1, 2), 3);",
            "assert_eq!(discounted_total_extra(1, 2), 3);",
        ] {
            assert!(
                test.body.contains(oracle),
                "fixture body holds the assertion"
            );
            assert_eq!(
                crate::analysis::classify::oracle_owner_call_is_shadowed(
                    test.body.as_str(),
                    oracle,
                    owner,
                    test,
                    &index
                ),
                None
            );
        }
        assert_eq!(
            crate::analysis::classify::owner_item_ask_count(),
            asks,
            "an assertion without an owner mention never reaches the body prefilter"
        );
        // Discriminating control: the naming assertion does ask, and a plain call
        // is not shadowed.
        assert_eq!(
            crate::analysis::classify::oracle_owner_call_is_shadowed(
                test.body.as_str(),
                "assert_eq!(discounted_total(1, 2), 3);",
                owner,
                test,
                &index
            ),
            Some(false)
        );
        assert_eq!(crate::analysis::classify::owner_item_ask_count(), asks + 1);
        Ok(())
    }

    #[test]
    fn the_shadow_check_scans_each_distinct_body_once_per_run() -> Result<(), String> {
        // The shadow check is asked once per (seam, naming test, oracle) and the
        // body does not change between asks; the item-syntax prefilter must run
        // once per distinct body in a run scope, not once per ask (#13577).
        let mut tests = String::new();
        for number in 0..5 {
            let nested = if number == 4 {
                "        fn discounted_total(a: u64, b: u64) -> u64 { b }\n"
            } else {
                ""
            };
            tests.push_str(&format!(
                "    #[test]\n    fn case_{number}() {{\n{nested}        assert_eq!(discounted_total({number}, 5), 1);\n        assert_eq!(discounted_total({number}, 6), 2);\n        assert!(discounted_total({number}, 7) > 0);\n    }}\n"
            ));
        }
        let source = format!(
            "pub fn discounted_total(a: u64, b: u64) -> u64 {{\n    a + b\n}}\n#[cfg(test)]\nmod tests {{\n    use super::discounted_total;\n{tests}}}\n"
        );
        let facts = RaRustSyntaxAdapter
            .summarize_file(std::path::Path::new("src/lib.rs"), &source)
            .map_err(|error| format!("source summarizes: {error}"))?;
        let owner = facts
            .functions
            .iter()
            .find(|function| function.name == "discounted_total")
            .ok_or("owner function is indexed")?;
        let index = RustIndex::default();
        let mut asks = Vec::new();
        for test in facts.tests.iter().filter(|t| t.name.starts_with("case_")) {
            for oracle in &test.assertions {
                asks.push((test, oracle.text.as_str()));
            }
        }
        assert_eq!(asks.len(), 15, "five tests with three assertions each");
        let repeats = 4;
        let answer = |(test, oracle): &(&TestSummary, &str)| {
            bare_owner_call_is_shadowed(test, owner, oracle, &index)
        };
        // Independent reference: the scan runs on the distinct bodies only.
        let distinct: std::collections::HashSet<&str> =
            asks.iter().map(|(test, _)| test.body.as_str()).collect();
        assert_eq!(distinct.len(), 5);
        // `use super::...` is not in a test body, so only case_4's nested fn
        // reads the tree; every other body is answered by the prefilter alone.
        let unscoped: Vec<bool> = asks.iter().map(answer).collect();
        let before = crate::analysis::classify::owner_item_scan_count();
        let scoped: Vec<Vec<bool>> = {
            let _scope = crate::analysis::syntax::run_memo::enter();
            (0..repeats)
                .map(|_| asks.iter().map(answer).collect())
                .collect()
        };
        for round in &scoped {
            assert_eq!(round, &unscoped, "the memo never changes an answer");
        }
        let scans = crate::analysis::classify::owner_item_scan_count() - before;
        assert_eq!(
            scans,
            distinct.len(),
            "one prefilter run per distinct body, not {} asks",
            asks.len() * repeats
        );
        assert!(
            unscoped.iter().skip(12).all(|shadowed| *shadowed),
            "the nested fn body shadows its owner calls"
        );
        Ok(())
    }

    /// #13868: the item-binding tree walk depends on the body and the owner,
    /// not on the assertion or the repeated asks, so every ask after the first
    /// reuses it.
    #[test]
    fn item_binding_walk_is_shared_across_asks_for_one_body() -> Result<(), String> {
        let source = "pub fn discounted_total(a: u64, b: u64) -> u64 {\n    a + b\n}\n#[cfg(test)]\nmod tests {\n    use super::discounted_total;\n    #[test]\n    fn case() {\n        {\n            fn discounted_total(a: u64, b: u64) -> u64 { b }\n            assert_eq!(discounted_total(1, 5), 1);\n        }\n        assert_eq!(discounted_total(2, 6), 2);\n        assert!(discounted_total(3, 7) > 0);\n    }\n}\n";
        let facts = RaRustSyntaxAdapter
            .summarize_file(std::path::Path::new("src/lib.rs"), source)
            .map_err(|error| format!("source summarizes: {error}"))?;
        let owner = facts
            .functions
            .iter()
            .find(|function| function.name == "discounted_total")
            .ok_or("owner function is indexed")?;
        let test = facts
            .tests
            .iter()
            .find(|test| test.name == "case")
            .ok_or("test is indexed")?;
        assert_eq!(test.assertions.len(), 3);
        let index = RustIndex::default();
        let before = crate::analysis::classify::item_binding_read_count();
        let answers: Vec<Vec<bool>> = (0..4)
            .map(|_| {
                test.assertions
                    .iter()
                    .map(|oracle| bare_owner_call_is_shadowed(test, owner, &oracle.text, &index))
                    .collect()
            })
            .collect();
        let reads = crate::analysis::classify::item_binding_read_count() - before;
        assert_eq!(reads, 1, "one walk for 12 asks of one body");
        // The shared walk must still answer each assertion from its own scope:
        // only the assertion inside the shadowing block is shadowed.
        for round in &answers {
            assert_eq!(
                round,
                &[true, false, false],
                "per-assertion answers survive sharing: {answers:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn non_equality_assertions_are_not_evaluable() -> Result<(), String> {
        for assertion in [
            "assert!(discounted_total(5_000, 5_000) > 0);",
            "assert!(matches!(discounted_total(5_000, 5_000), 3_500));",
            "assert_eq!(result, Ok(()));",
        ] {
            assert_eq!(
                verdict_for_owner(BOUNDARY_OWNER, assertion)?,
                ExactValueVerdict::NotEvaluable,
                "{assertion}"
            );
        }
        Ok(())
    }

    /// Each `#[case(..)]` row of an rstest table is folded on its own: one
    /// wrong row fails at baseline, so it contradicts the whole test.
    #[test]
    fn an_rstest_case_row_is_folded_with_its_own_literals() -> Result<(), String> {
        let verdict = |rows: &str| -> Result<ExactValueVerdict, String> {
            let source = format!(
                "pub fn weight(x: u32) -> u32 {{\n    x * 3\n}}\n#[cfg(test)]\nmod tests {{\n    use super::weight;\n    use rstest::rstest;\n    #[rstest]\n{rows}\n    fn weighs(#[case] x: u32, #[case] expected: u32) {{\n        assert_eq!(weight(x), expected);\n    }}\n}}\n"
            );
            let facts = RaRustSyntaxAdapter
                .summarize_file(std::path::Path::new("src/lib.rs"), &source)
                .map_err(|error| format!("source summarizes: {error}"))?;
            let owner = facts
                .functions
                .iter()
                .find(|function| function.name == "weight")
                .ok_or("owner function is indexed")?;
            let test = facts
                .tests
                .iter()
                .find(|test| test.name == "weighs")
                .ok_or("rstest test is indexed")?;
            let assertion = test
                .assertions
                .first()
                .ok_or("the rstest test carries its assertion")?;
            Ok(exact_value_assertion_verdict_for_test(
                Some(owner),
                &assertion.text,
                test,
                &RustIndex::default(),
            ))
        };
        assert_eq!(
            verdict("    #[case(4, 12)]\n    #[case::five(5, 15)]")?,
            ExactValueVerdict::Consistent
        );
        assert_eq!(
            verdict("    #[case(4, 12)]\n    #[case::five(5, 14)]")?,
            ExactValueVerdict::Contradicted {
                expected: "14".to_string(),
                evaluated: 15,
            }
        );
        // A row value the fold cannot read leaves the table not evaluable.
        assert_eq!(
            verdict("    #[case(4, 12)]\n    #[case(5, LIMIT)]")?,
            ExactValueVerdict::NotEvaluable
        );
        Ok(())
    }

    fn fold_text(body: &str, arguments: &[i128]) -> Option<i128> {
        fold_function_text(body, arguments)
    }

    #[test]
    fn integer_methods_fold_on_integer_receivers() {
        let pow = "fn f(a: u32, b: u64) -> u64 { b * 3u64.pow(a) }";
        assert_eq!(fold_text(pow, &[0, 100]), Some(100));
        assert_eq!(fold_text(pow, &[2, 10]), Some(90));
        let min = "fn f(a: u32) -> u32 { a.min(5) }";
        assert_eq!(fold_text(min, &[3]), Some(3));
        assert_eq!(fold_text(min, &[9]), Some(5));
        let max = "fn f(a: u32) -> u32 { a.max(5).min(8) }";
        assert_eq!(fold_text(max, &[1]), Some(5));
        assert_eq!(fold_text(max, &[9]), Some(8));
    }

    #[test]
    fn unsupported_methods_floats_and_overflow_stay_not_evaluable() {
        // Only pow/min/max fold; any other method, a float literal and a
        // `pow` that overflows the declared width fail the whole fold.
        assert_eq!(fold_text("fn f(a: u32) -> u32 { a.abs() }", &[1]), None);
        assert_eq!(fold_text("fn f(a: u32) -> u32 { a.pow(-1) }", &[1]), None);
        assert_eq!(fold_text("fn f(a: u32) -> u32 { a * 0.85 }", &[1]), None);
        assert_eq!(fold_text("fn f(a: u32) -> u8 { 3u8.pow(a) }", &[9]), None);
    }

    #[test]
    fn bitwise_shift_clamp_and_saturating_forms_fold_with_rust_precedence() {
        let fold = |expression: &str, argument: i128| {
            fold_text(
                &format!("fn f(a: u32) -> u32 {{ {expression} }}"),
                &[argument],
            )
        };
        // `&` binds tighter than `^`, which binds tighter than `|`.
        assert_eq!(fold("a | 4 ^ 6 & 3", 1), Some(1 | (4 ^ (6 & 3))));
        // Shifts bind tighter than `&` and looser than `+`.
        assert_eq!(fold("a + 1 << 2 & 0xF0", 7), Some(((7 + 1) << 2) & 0xF0));
        assert_eq!(fold("(a * 3) >> 4", 40), Some(7));
        assert_eq!(fold("a & 0b101", 7), Some(5));
        // Comparison is looser than the bitwise operators.
        assert_eq!(
            fold_text("fn f(a: u32) -> bool { a & 1 == 1 }", &[3]),
            None,
            "a bool-returning body is not an integer fold"
        );
        assert_eq!(fold("a.clamp(2, 5)", 9), Some(5));
        assert_eq!(fold("a.clamp(2, 5)", 0), Some(2));
        assert_eq!(fold("a.saturating_sub(10)", 4), Some(0));
        assert_eq!(fold("a.saturating_add(10)", 4), Some(14));
    }

    #[test]
    fn unsound_bitwise_shift_clamp_and_saturating_forms_stay_not_evaluable() {
        // A shift amount past the width, a left shift that overflows the
        // declared width, inverted clamp bounds, a saturating form with no
        // declared return width and a stray `|` (a closure bar) fail the fold.
        assert_eq!(fold_text("fn f(a: u32) -> u32 { a >> 200 }", &[1]), None);
        assert_eq!(fold_text("fn f(a: u32) -> u32 { a >> 32 }", &[1]), None);
        assert_eq!(
            fold_text("fn f(a: u32) -> u32 { a >> 31 }", &[1 << 31]),
            Some(1)
        );
        // The operand's width is unknown unless parameters and return agree.
        assert_eq!(fold_text("fn f(a: u8) -> u32 { a >> 1 }", &[4]), None);
        assert_eq!(fold_text("fn f(a: usize) -> usize { a << 63 }", &[2]), None);
        assert_eq!(
            fold_text(
                "fn f(a: u8) -> i32 { if a.saturating_sub(5) == 0 { 1 } else { 0 } }",
                &[3]
            ),
            None
        );
        assert_eq!(fold_text("fn f(a: u8) -> u8 { a << 7 }", &[3]), None);
        assert_eq!(
            fold_text("fn f(a: u32) -> u32 { a.clamp(5, 2) }", &[1]),
            None
        );
        assert_eq!(
            fold_text("fn f(a: u32) -> bool { a.saturating_sub(1) > 0 }", &[3]),
            None
        );
        assert_eq!(
            fold_text("fn f(a: u32) -> u32 { a.min(|b| b) }", &[3]),
            None
        );
    }

    fn invisible_reason(
        owner: &str,
        before: &str,
        after: &str,
        test: &str,
    ) -> Result<Option<InvisibilityReason>, String> {
        let adapter = RaRustSyntaxAdapter;
        let source = format!("{owner}\n\n{test}\n");
        let facts = adapter
            .summarize_file(std::path::Path::new("src/lib.rs"), &source)
            .map_err(|error| format!("source summarizes: {error}"))?;
        let owner = facts
            .functions
            .iter()
            .find(|function| function.name == "owner")
            .ok_or("owner function is indexed")?;
        let tests = facts.tests.iter().collect::<Vec<_>>();
        Ok(change_is_invisible_to_every_assertion(
            owner, before, after, &tests,
        ))
    }

    fn invisible(owner: &str, before: &str, after: &str, test: &str) -> Result<bool, String> {
        Ok(invisible_reason(owner, before, after, test)?.is_some())
    }

    const CAP: &str = "pub fn owner(n: u32) -> u32 {\n    n.min(6)\n}";

    #[test]
    fn an_assertion_below_the_cap_cannot_see_the_raised_cap() -> Result<(), String> {
        let test = "#[test]\nfn low() {\n    assert_eq!(owner(3), 3);\n}";
        assert!(invisible(CAP, "n.min(5)", "n.min(6)", test)?);
        Ok(())
    }

    const POWER: &str =
        "pub fn owner(attempt: u32, base: u64) -> u64 {\n    base * 3u64.pow(attempt)\n}";

    #[test]
    fn a_relational_sibling_that_holds_on_both_versions_stays_invisible() -> Result<(), String> {
        // `owner(3,100) > owner(1,100)` is 2700 > 300 changed and 800 > 200 before.
        let test = "#[test]\nfn a() {\n    assert_eq!(owner(0, 100), 100);\n}\n#[test]\nfn grows() {\n    assert!(owner(3, 100) > owner(1, 100));\n}";
        assert!(invisible(
            POWER,
            "base * 2u64.pow(attempt)",
            "base * 3u64.pow(attempt)",
            test
        )?);
        // The relational member names the reason: the asserted inputs may
        // evaluate differently, so the caller owes the truth-value summary,
        // not "no input reaches a difference" (#10916).
        assert_eq!(
            invisible_reason(
                POWER,
                "base * 2u64.pow(attempt)",
                "base * 3u64.pow(attempt)",
                test
            )?,
            Some(InvisibilityReason::RelationalTruthUnchanged)
        );
        // The equality-only shape keeps the value-equality reason.
        let equality_only = "#[test]\nfn a() {\n    assert_eq!(owner(0, 100), 100);\n}";
        assert_eq!(
            invisible_reason(
                POWER,
                "base * 2u64.pow(attempt)",
                "base * 3u64.pow(attempt)",
                equality_only
            )?,
            Some(InvisibilityReason::SameValueAtEveryAssertedInput)
        );
        Ok(())
    }

    #[test]
    fn a_relational_assertion_that_flips_between_versions_is_visible() -> Result<(), String> {
        // 2700 > 1000 changed, 800 > 1000 before: this test can tell them apart.
        let test = "#[test]\nfn a() {\n    assert_eq!(owner(0, 100), 100);\n}\n#[test]\nfn big() {\n    assert!(owner(3, 100) > 1000);\n}";
        assert!(!invisible(
            POWER,
            "base * 2u64.pow(attempt)",
            "base * 3u64.pow(attempt)",
            test
        )?);
        Ok(())
    }

    #[test]
    fn a_relational_assertion_with_an_unfoldable_side_keeps_the_credit() -> Result<(), String> {
        let test =
            "#[test]\nfn a() {\n    let n = 3;\n    assert!(owner(n, 100) > owner(1, 100));\n}";
        assert!(!invisible(
            POWER,
            "base * 2u64.pow(attempt)",
            "base * 3u64.pow(attempt)",
            test
        )?);
        let test = "#[test]\nfn a() {\n    assert!(owner(3, 100) > owner(1, 100) && true);\n}";
        assert!(!invisible(
            POWER,
            "base * 2u64.pow(attempt)",
            "base * 3u64.pow(attempt)",
            test
        )?);
        Ok(())
    }

    #[test]
    fn an_equivalent_rewrite_is_not_reported_as_invisible() -> Result<(), String> {
        let owner = "pub fn owner(n: u32) -> u32 {\n    3 * n\n}";
        let test = "#[test]\nfn a() {\n    assert_eq!(owner(4), 12);\n}";
        assert!(!invisible(owner, "n * 3", "3 * n", test)?);
        Ok(())
    }

    #[test]
    fn one_separating_call_or_an_unreadable_call_is_not_invisible() -> Result<(), String> {
        let separating = "#[test]\nfn a() {\n    assert_eq!(owner(3), 3);\n}\n#[test]\nfn b() {\n    assert_eq!(owner(9), 6);\n}";
        assert!(!invisible(CAP, "n.min(5)", "n.min(6)", separating)?);
        let unreadable = "#[test]\nfn a() {\n    assert_eq!(owner(compute()), 3);\n}";
        assert!(!invisible(CAP, "n.min(5)", "n.min(6)", unreadable)?);
        // A call outside an equality assertion is not folded either.
        let outside = "#[test]\nfn a() {\n    let v = owner(3);\n    assert!(v > 0);\n}";
        assert!(!invisible(CAP, "n.min(5)", "n.min(6)", outside)?);
        // A second owner call in the expected operand, or beside the
        // assertion, can separate the versions at an input the fold never saw.
        let expected_side = "#[test]\nfn a() {\n    assert_eq!(owner(3), owner(9) - 3);\n}";
        assert!(!invisible(CAP, "n.min(5)", "n.min(6)", expected_side)?);
        let beside =
            "#[test]\nfn a() {\n    let wide = owner(9);\n    assert_eq!(owner(3), wide);\n}";
        assert!(!invisible(CAP, "n.min(5)", "n.min(6)", beside)?);
        // The changed text must occur exactly once in the owner.
        let low = "#[test]\nfn a() {\n    assert_eq!(owner(3), 3);\n}";
        assert!(!invisible(CAP, "n.min(5)", "n.max(6)", low)?);
        Ok(())
    }
}

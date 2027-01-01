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

use crate::analysis::body_memo::BodyMemo;
use crate::analysis::classify::oracle_owner_call_is_shadowed;
use crate::analysis::extract::{equality_assertion_arguments, outer_assertion_condition};
use crate::analysis::facts::OracleFact;
use crate::analysis::facts::TestFact as TestSummary;
use crate::analysis::facts::{FunctionSummary, SourceText};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::run_memo::{self, Product};
use crate::analysis::syntax::{
    parse_clean_expression, parse_clean_source_file, parse_clean_source_file_memoized,
};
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
    Contradicted { expected: String, evaluated: String },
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
    if owner.is_some_and(|owner| {
        crate::analysis::classify::owner_uses_rebound_integer_name(owner, index)
    }) {
        return ExactValueVerdict::NotEvaluable;
    }
    let shadowed =
        owner.is_some_and(|owner| bare_owner_call_is_shadowed(test, owner, oracle_text, index));
    if !shadowed
        && let Some(verdict) =
            owner.and_then(|owner| unit_variant_verdict(owner, oracle_text, index))
    {
        return verdict;
    }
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

/// #15274: an `assert_eq!(owner(..), Enum::X)` against an owner whose whole
/// body is `Enum::Y`, where `X` and `Y` are two different unit variants of
/// the one enum the owner's file declares with derived equality
/// ([`crate::analysis::classify::distinct_local_unit_variants`]): the
/// assertion fails on the current owner, so it is contradicted, as an
/// integer literal the owner does not fold to is. `None` (today's reading)
/// for any other shape, a matching variant or an `assert_ne!`.
fn unit_variant_verdict(
    owner: &FunctionSummary,
    oracle_text: &str,
    index: &RustIndex,
) -> Option<ExactValueVerdict> {
    let (asserts_inequality, arguments) = equality_assertion_shape(oracle_text)?;
    if asserts_inequality {
        return None;
    }
    let [actual, expected, ..] = arguments.as_slice() else {
        return None;
    };
    // The expected text is a cheap no for most assertions; the owner's tail
    // needs its body parsed.
    let (expected_enum, expected_variant) = expected.trim().split_once("::")?;
    owner_call_arguments(actual, &owner.name)?;
    let (tail_enum, tail_variant) =
        crate::analysis::classify::whole_body_unit_variant_tail(&owner.body)?;
    if expected_enum != tail_enum {
        return None;
    }
    let source = &index.files().get(&owner.file)?.source;
    crate::analysis::classify::distinct_local_unit_variants(
        source,
        &tail_enum,
        &tail_variant,
        expected_variant,
    )
    .then(|| ExactValueVerdict::Contradicted {
        expected: expected.trim().to_string(),
        evaluated: format!("{tail_enum}::{tail_variant}"),
    })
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
    if bare_owner_call_is_shadowed(test, owner, oracle_text, index)
        || crate::analysis::classify::owner_uses_rebound_integer_name(owner, index)
    {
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
            evaluated: i128::from(actual).to_string(),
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
fn fold_boolean_owner_call(owner: &FunctionSummary, arguments: &[String]) -> Option<bool> {
    let parse = parse_clean_source_file_memoized(owner.body.as_str())?;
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
    let [left, right, ..] = arguments.as_slice() else {
        return ExactValueVerdict::NotEvaluable;
    };
    // Both macros are symmetric, so the owner call may be either operand
    // (`assert_eq!(7, f())`, #18248). The left operand keeps precedence.
    let Some((call_arguments, expected)) = owner_call_arguments(left, &owner.name)
        .map(|call| (call, right))
        .or_else(|| owner_call_arguments(right, &owner.name).map(|call| (call, left)))
    else {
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
            evaluated: actual_value.to_string(),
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
    /// #19793: the owner as it stood before the diff, when the diff changes
    /// more than the probe's line and shows every old line. `None` reads the
    /// old version by swapping the probe's old text into the new owner.
    old_owner: Option<String>,
    baseline: OnceLock<Option<String>>,
    /// #19786: the fold evaluates each integer type in the built-in range of
    /// its spelling. When the owner's file may rebind a primitive integer
    /// name or glob-import beyond its parent (#16447), the both-versions
    /// comparison is not trusted.
    integer_names_trusted: bool,
    /// #21280: the owner takes a `char`, so its texts and each call are read
    /// with `char` values as code points.
    reads_chars: bool,
    /// #19662: the comparison reads module integer consts as their
    /// literals. Before that reading such an owner kept no pin behind a
    /// collapsing step, so it credits a call only where both versions were
    /// evaluated and differ; see [`Self::refuses_call`].
    reads_module_constants: bool,
}

impl PointerReturnChange {
    pub(in crate::analysis) fn new(
        owner: &FunctionSummary,
        before: Option<&str>,
        after: &str,
        integer_names_trusted: bool,
    ) -> Option<Self> {
        let before = before?;
        if before == after || owner.body.matches(after).count() != 1 {
            return None;
        }
        // #19705: byte literals are read as their `u8` integers on both
        // versions, and at each call in [`Self::refuses_call`].
        let reads_chars = char_literal::takes_char(owner.body.as_str());
        let current: SourceText = read_quoted_literals(owner.body.as_str(), reads_chars)
            .map_or_else(|| owner.body.clone(), Into::into);
        let after = read_quoted_literals(after, reads_chars).unwrap_or_else(|| after.to_string());
        // `'a'` is read as `97u32`, which the owner may spell elsewhere too.
        if current.matches(after.as_str()).count() != 1 {
            return None;
        }
        Some(Self {
            current,
            before: read_quoted_literals(before, reads_chars).unwrap_or_else(|| before.to_string()),
            after,
            old_owner: None,
            baseline: OnceLock::new(),
            reads_chars,
            integer_names_trusted,
            reads_module_constants: false,
        })
    }

    /// #19793: the same comparison against the owner's real old text. Where
    /// the diff changes several owner lines, swapping the probe's old line
    /// into the new owner builds a mixture that is neither version.
    pub(in crate::analysis) fn against_old_owner(mut self, old_owner: Option<&str>) -> Self {
        self.old_owner = old_owner.map(|old| {
            read_quoted_literals(old, self.reads_chars).unwrap_or_else(|| old.to_string())
        });
        self.baseline = OnceLock::new();
        self
    }

    /// The owner text before the change.
    fn baseline_text(&self) -> String {
        self.old_owner
            .clone()
            .unwrap_or_else(|| self.current.replacen(&self.after, &self.before, 1))
    }

    /// #19662: the same comparison after the module integer consts the
    /// owner names are read as their literals (see [`module_const_inline`]),
    /// so `(BASE_MS * 2u64.pow(attempt)).min(5_000)` is evaluated at each
    /// asserted call like its literal spelling. `None` when the owner names
    /// no such const or any refusal there applies.
    pub(in crate::analysis) fn with_module_constants<'s>(
        owner: &FunctionSummary,
        before: Option<&str>,
        after: &str,
        index: &RustIndex,
        file_source: impl Fn() -> Option<&'s str>,
        changed_new_lines: &[usize],
        old_owner: Option<&str>,
    ) -> Option<Self> {
        let old_owner = match old_owner {
            Some(old) => Some(module_const_inline::inline_in_old_owner(
                owner,
                old,
                &file_source,
                changed_new_lines,
            )?),
            None => None,
        };
        let (inlined, before, after) = module_const_inline::inline_module_integer_constants(
            owner,
            before?,
            after,
            file_source,
            changed_new_lines,
        )?;
        let integer_names_trusted =
            crate::analysis::classify::owner_file_keeps_integer_names(owner, index);
        let mut change = Self::new(&inlined, Some(&before), &after, integer_names_trusted)?
            .against_old_owner(old_owner.as_deref());
        change.reads_module_constants = true;
        Some(change)
    }

    /// Whether this comparison was built by reading module integer consts.
    pub(in crate::analysis) fn reads_module_constants(&self) -> bool {
        self.reads_module_constants
    }

    /// The baseline body, when the fold reads both versions and a small
    /// input grid finds a call at which they differ.
    fn folded_baseline(&self) -> Option<&String> {
        if !self.integer_names_trusted {
            return None;
        }
        self.baseline
            .get_or_init(|| {
                let baseline = self.baseline_text();
                OwnerFold::read(&self.current)
                    .zip(OwnerFold::read(&baseline))
                    .is_some_and(|(current, baseline)| {
                        versions_differ_on_small_inputs(&current, &baseline)
                    })
                    .then_some(baseline)
            })
            .as_ref()
    }

    /// #17872: whether the fold evaluates both versions of the owner, so a
    /// call at which they agree is caught by [`Self::refuses_call`]
    /// and the both-versions reading, not left to the changed text's shape.
    ///
    /// A shared constructor or one-argument call peeled off both versions
    /// (#15414, #17347) counts when the fold reads both payloads: that
    /// reading already compares the two payloads at the asserted call.
    pub(in crate::analysis) fn folds_both_versions(&self) -> bool {
        if !self.integer_names_trusted {
            return false;
        }
        if self.folded_baseline().is_some() {
            return true;
        }
        let baseline = self.baseline_text();
        shared_constructor_payloads(&self.current, &baseline).is_some_and(|(current, baseline)| {
            OwnerFold::read(&current).is_some() && OwnerFold::read(&baseline).is_some()
        })
    }

    /// Whether a pin on `call` is refused. A plain comparison refuses only
    /// a completed comparison that proves this call misses the change:
    /// unknown folds and equivalent rewrites keep their reading. A
    /// comparison that reads module integer consts (#19662) is the only
    /// thing admitting its pin, so it also refuses a call it cannot evaluate
    /// (a variable argument, a loop binding): credit needs both versions
    /// evaluated and different there.
    pub(in crate::analysis) fn refuses_call(&self, call: &str) -> bool {
        self.refuses_call_in(call, None)
    }

    /// [`Self::refuses_call`], with a plain-name argument read as the
    /// integer literal its one immutable `let` binds in `test_body` (#17956,
    /// see [`let_bound_argument`]), so a derived pin reads `owner(n)` under
    /// `let n = 0;` as the bare call does.
    pub(in crate::analysis) fn refuses_call_in_test(&self, call: &str, test_body: &str) -> bool {
        self.refuses_call_in(call, Some(test_body))
    }

    fn refuses_call_in(&self, call: &str, test_body: Option<&str>) -> bool {
        match self.versions_agree_at_call(call, test_body) {
            Some(agree) => agree,
            None => self.reads_module_constants,
        }
    }

    /// #22022: a new absolute-import reading needs positive evidence at
    /// this call. The expected integer must match exactly one version.
    pub(in crate::analysis) fn literal_pin_separates(&self, call: &str, expected: &str) -> bool {
        let comparison = owner_comparison_integer_suffix(self.current.as_ref());
        if expected_integer_literal_fits_its_spelling(expected, comparison) != Some(true) {
            return false;
        }
        let Some(value) = fold_expression(expected, &BTreeMap::new()) else {
            return false;
        };
        self.versions_at_call(call, None)
            .is_some_and(|(after, before)| (value == after) != (value == before))
    }

    /// #19662 review: whether `expected` is an integer the fold reads that
    /// neither version returns at `call` (`assert_eq!(delay_ms(6), 999)`
    /// against 6400 and 5000). Such an assertion fails on the code before
    /// and after the change, so it does not tell them apart. An expected
    /// operand the fold does not read (a named value, a call) says nothing.
    pub(in crate::analysis) fn expected_matches_neither_version(
        &self,
        call: &str,
        expected: &str,
    ) -> bool {
        let comparison = owner_comparison_integer_suffix(self.current.as_ref());
        // A compound operand has no single spelling to check; each literal in
        // it may wrap on its own (`5_001u64.min(18_446_744_073_709_556_616u64)`).
        if !expected_integer_literal_fits_its_spelling(expected, comparison)
            .unwrap_or_else(|| every_integer_literal_fits(expected, comparison))
        {
            return false;
        }
        let Some(expected_value) = fold_expression(expected, &BTreeMap::new()) else {
            return false;
        };
        if self
            .fold_changed_at_call(call, None)
            .is_some_and(|changed| expected_value == changed)
        {
            return false;
        }
        let Some((changed, unchanged)) = self.versions_at_call(call, None) else {
            return false;
        };
        expected_value != changed && expected_value != unchanged
    }

    /// #21004: whether both versions are evaluated at `call` and return
    /// different values there.
    pub(in crate::analysis) fn versions_differ_at_call(&self, call: &str) -> bool {
        self.versions_agree_at_call(call, None) == Some(false)
    }

    /// Both versions folded at the literal arguments of `call`: `Some(true)`
    /// when they return one value, `Some(false)` when they differ, `None`
    /// when either version or an argument is not read.
    fn versions_agree_at_call(&self, call: &str, test_body: Option<&str>) -> Option<bool> {
        self.versions_at_call(call, test_body)
            .map(|(changed, unchanged)| changed == unchanged)
    }

    fn call_fold_arguments(
        &self,
        call: &str,
        test_body: Option<&str>,
    ) -> Option<(Vec<String>, String, String)> {
        let read_call = read_quoted_literals(call, self.reads_chars);
        let call = read_call.as_deref().unwrap_or(call);
        let open = call.find('(')?;
        let inside = super::delimited_contents_at(call, open)?;
        let arguments = super::split_top_level_commas(&inside);
        let arguments = match test_body {
            Some(body) => let_bound_argument::with_let_bound_literals(body, arguments),
            None => arguments,
        };
        let callee = call.get(..open)?.trim();
        let owner_name = callee
            .rsplit("::")
            .next()
            .unwrap_or(callee)
            .trim()
            .to_string();
        let outer_path = callee.strip_suffix(owner_name.as_str())?.to_string();
        Some((arguments, owner_name, outer_path))
    }

    /// The changed owner folded at the literal arguments of `call`, without
    /// reading the baseline body (#19861 work-budget review).
    fn fold_changed_at_call(&self, call: &str, test_body: Option<&str>) -> Option<i128> {
        let (arguments, owner_name, outer_path) = self.call_fold_arguments(call, test_body)?;
        fold_call_arguments(&self.current, arguments, &owner_name, &outer_path)
    }

    /// The changed and the baseline owner folded at the literal arguments
    /// of `call`.
    fn versions_at_call(&self, call: &str, test_body: Option<&str>) -> Option<(i128, i128)> {
        let baseline = self.folded_baseline()?;
        let (arguments, owner_name, outer_path) = self.call_fold_arguments(call, test_body)?;
        let changed =
            fold_call_arguments(&self.current, arguments.clone(), &owner_name, &outer_path)?;
        let unchanged = fold_call_arguments(baseline, arguments, &owner_name, &outer_path)?;
        Some((changed, unchanged))
    }
}

/// `text` with its byte literals read as integers (#19705), and with
/// `reads_chars` its `char` values as code points (#21280). `None` when it
/// holds none.
fn read_quoted_literals(text: &str, reads_chars: bool) -> Option<String> {
    let bytes = byte_literal::read_byte_literals(text);
    let chars = reads_chars
        .then(|| char_literal::read_chars(bytes.as_deref().unwrap_or(text)))
        .flatten();
    chars.or(bytes)
}

/// #17347: [`change_is_invisible_to_every_assertion`] after the module
/// integer consts the owner names are read as their literals; see
/// [`module_const_inline`]. `changed_new_lines` are the new-side lines the
/// diff adds or removes in the owner's file; `old_owner` is as in
/// [`ReceiverReadings::old_owner`]. `None` when the owner names none or any
/// refusal there applies.
pub(in crate::analysis) fn change_is_invisible_with_module_constants<'s>(
    owner: &FunctionSummary,
    (before, after, old_owner): (&str, &str, Option<&str>),
    tests: &[&TestSummary],
    file_source: impl Fn() -> Option<&'s str>,
    changed_new_lines: &[usize],
    integer_names_trusted: bool,
    index: Option<&RustIndex>,
) -> Option<InvisibilityReason> {
    let old_owner = match old_owner {
        Some(old) => Some(module_const_inline::inline_in_old_owner(
            owner,
            old,
            &file_source,
            changed_new_lines,
        )?),
        None => None,
    };
    let (inlined, before, after) = module_const_inline::inline_module_integer_constants(
        owner,
        before,
        after,
        file_source,
        changed_new_lines,
    )?;
    // #18353: the inlined owner text is not the indexed body the helper
    // resolution read, so this reading folds no helper call.
    change_is_invisible_at_receiver(
        &inlined,
        &before,
        &after,
        tests,
        ReceiverReadings {
            old_owner: old_owner.as_deref(),
            ..ReceiverReadings::default()
        },
        integer_names_trusted,
        index,
    )
}

/// #19069: the value `body` returns at `arguments`, each a literal the fold
/// reads or a nested call to the same owner, folded first through the same
/// `body`. `None` when any part does not complete. Nested arguments follow
/// [`nested_argument`] and need a fixed-width signature.
fn fold_call_arguments(
    body: &str,
    arguments: Vec<String>,
    owner_name: &str,
    outer_path: &str,
) -> Option<i128> {
    let environment = BTreeMap::new();
    let mut values = Vec::new();
    for argument in arguments {
        values.push(match nested_argument(&argument, owner_name, outer_path)? {
            NestedArgument::Literal => fold_expression(&argument, &environment)?,
            NestedArgument::Call(inner) => {
                if !has_fixed_width_integer_signature(body) {
                    return None;
                }
                fold_call_arguments(body, inner, owner_name, outer_path)?
            }
        });
    }
    fold_function_text(body, &values)
}

/// #19069: one rule for an argument of a nested owner call, shared by the
/// infection fold and the derived-pin fold. The whole trimmed argument is
/// either free of the owner's name (a literal for the caller's fold to read)
/// or exactly one owner call, spelled with the outer call's own path, whose closing paren ends it. A wrapper, an
/// operator, a cast, a method call or a path around the inner call is not
/// established: `None` keeps the caller's reading.
enum NestedArgument {
    Literal,
    Call(Vec<String>),
}

fn nested_argument(argument: &str, owner_name: &str, outer_path: &str) -> Option<NestedArgument> {
    if count_name_tokens(argument, owner_name) == 0 {
        return Some(NestedArgument::Literal);
    }
    // The inner call must be spelled with exactly the outer call's path
    // (`weight(weight(0))`, `crate::weight(crate::weight(0))`). Any other
    // path (`dep::weight(0)`, `u32::count_zeros(0)` under an owner named
    // `count_zeros`) is not resolved here and may name another function
    // whose value the owner's body does not compute, so folding it would
    // withhold true credit.
    if call_path_prefix(argument, owner_name)? != outer_path {
        return None;
    }
    owner_call_arguments(argument, owner_name)
        .or_else(|| qualified_owner_call_arguments(argument, owner_name))
        .map(NestedArgument::Call)
}

/// #19069: the path text written directly before the first `owner_name(`
/// call in `text` (`crate::` in `crate::weight(0)`, empty for a bare call).
fn call_path_prefix(text: &str, owner_name: &str) -> Option<String> {
    let open = super::named_call_open_paren_index(text, owner_name)?;
    let before = text.get(..open.checked_sub(owner_name.len())?)?;
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, ch)| crate::analysis::is_name_letter(ch) || matches!(ch, '_' | ':'))
        .last()
        .map_or(before.len(), |(index, _)| index);
    Some(before.get(start..)?.to_string())
}

/// #19069: whether `text` is a free function whose return type and every
/// parameter type is a fixed-width integer the fold enforces the range of
/// ([`declared_integer_range`]). An alias, a path-qualified primitive or any
/// other type leaves the fold on exact i128 arithmetic, where an overflow
/// looks like a completed scalar, so the discarded and nested withholds
/// refuse such an owner.
pub(super) fn has_fixed_width_integer_signature(text: &str) -> bool {
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file_memoized(text) else {
        return false;
    };
    let Some(function) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
        return false;
    };
    let Some(param_list) = function.param_list() else {
        return false;
    };
    function
        .ret_type()
        .is_some_and(|ret| declared_integer_range(&ret.syntax().text().to_string()).is_some())
        && param_list.self_param().is_none()
        && param_list.params().all(|param| {
            param
                .ty()
                .is_some_and(|ty| declared_integer_range(&ty.syntax().text().to_string()).is_some())
        })
}

/// Whether the changed expression is invisible to every call the related
/// tests make (#8659): each test is a plain `#[test]` whose assertions are all
/// equality assertions over one bare call of `owner` with literal arguments,
/// and the owner folds to the same value at each call whether it holds
/// `after` (the current text) or `before`, while a small input grid does find
/// a call where the two differ (an equivalent rewrite is not reported). Such a test passes on the baseline
/// and on the change, so it cannot reveal the difference even though its
/// exact assertion shares the owner. For a changed integer multiplier, a local
/// binding or constant table may also establish the input. An unread binding
/// or nullary helper leaves that input unestablished (#17988). Calls outside
/// assertions and other unevaluable owner shapes retain their existing reading.
/// The reason selects the matching infection summary (#8659, #10916).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum InvisibilityReason {
    /// Every equality assertion folds the owner to the same value at its
    /// asserted input on both versions: no asserted input reaches a
    /// difference.
    SameValueAtEveryAssertedInput,
    /// A relational assertion's comparison folds to the same truth value on
    /// both versions, or an equality's operand carries the owner's value
    /// through arithmetic that folds to one value on both (#17872): the
    /// asserted inputs may evaluate differently, yet no assertion's outcome
    /// distinguishes them.
    RelationalTruthUnchanged,
    /// At least one input to a changed multiplier comes through a binding.
    /// No readable input separates the versions, but some may be unread.
    BoundMultiplierInput { every_input_zero: bool },
}

impl InvisibilityReason {
    pub(in crate::analysis) fn bound_multiplier_stage(
        every_input_zero: bool,
    ) -> crate::domain::StageEvidence {
        use crate::domain::{Confidence, StageEvidence, StageState};
        let (confidence, summary) = if every_input_zero {
            (
                Confidence::Medium,
                "Every asserted multiplier input is zero, so the changed expression and its baseline evaluate to the same value",
            )
        } else {
            (
                Confidence::Low,
                "A zero input hides the changed multiplier. No asserted input was established to distinguish the two versions",
            )
        };
        StageEvidence::new(StageState::Weak, confidence, summary)
    }
}

#[cfg(test)]
pub(in crate::analysis) fn change_is_invisible_to_every_assertion(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    tests: &[&TestSummary],
    helpers: Option<&FoldHelpers>,
    integer_names_trusted: bool,
    index: Option<&RustIndex>,
) -> Option<InvisibilityReason> {
    change_is_invisible_at_receiver(
        owner,
        before,
        after,
        tests,
        ReceiverReadings {
            helpers,
            ..ReceiverReadings::default()
        },
        integer_names_trusted,
        index,
    )
}

/// What the project establishes about the owner's receiver and the helpers it
/// calls, for folding a call the assertion does not spell in literals alone.
#[derive(Clone, Copy, Default)]
pub(in crate::analysis) struct ReceiverReadings<'a> {
    /// #17347: the declared discriminants of a fieldless self enum.
    pub(in crate::analysis) discriminants: Option<&'a ReceiverDiscriminants>,
    /// #18865: the constructors of a tuple-struct self type.
    pub(in crate::analysis) constructors: Option<&'a ReceiverConstructors>,
    /// #18353: the helpers the owner's body calls.
    pub(in crate::analysis) helpers: Option<&'a FoldHelpers>,
    /// #19793: the owner's whole text before the diff, when the diff changes
    /// more than the probe's line and shows every old line. `None` reads the
    /// old version by swapping the probe's old text into the new owner.
    pub(in crate::analysis) old_owner: Option<&'a str>,
}

/// [`change_is_invisible_to_every_assertion`], also reading a method that
/// uses its receiver only as `*self as <int>` when `discriminants` carries
/// its self enum's declared discriminants (#17347): each `Type::Variant.name()`
/// call is folded at that variant's discriminant. See [`enum_cast_receiver`].
#[cfg(test)]
pub(in crate::analysis) fn change_is_invisible_at_receiver_discriminants(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    tests: &[&TestSummary],
    helpers: Option<&FoldHelpers>,
    discriminants: Option<&ReceiverDiscriminants>,
) -> Option<InvisibilityReason> {
    let receiver = ReceiverReadings {
        discriminants,
        helpers,
        ..ReceiverReadings::default()
    };
    change_is_invisible_at_receiver(owner, before, after, tests, receiver, true, None)
}

/// [`change_is_invisible_at_receiver_discriminants`], also reading a call
/// whose receiver one of the self type's own constructors builds at literal
/// arguments (#18865). See [`constructor_receiver`].
pub(in crate::analysis) fn change_is_invisible_at_receiver(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    tests: &[&TestSummary],
    receiver: ReceiverReadings<'_>,
    integer_names_trusted: bool,
    index: Option<&RustIndex>,
) -> Option<InvisibilityReason> {
    // #19786: the both-versions fold reads integer types by spelling; refuse
    // when the owner's file may bind a primitive integer name or glob-import
    // beyond its parent, as for the closed guard-return subset (#16447).
    if !integer_names_trusted {
        return None;
    }
    change_is_invisible_given(owner, before, after, tests, receiver, (owner, false), index)
}

/// #20135: [`change_is_invisible_to_every_assertion`] for `stand_in`, the
/// owner seen from a wrapper's signature. Keep the original owner to spot
/// its self calls even after inlining. `owner_separates` says that the
/// owner itself returns different values at some input
/// ([`versions_differ_somewhere`]). A wrapper can hide that difference at
/// every input of its own (`weight(count - count)`), which is a gap and not an
/// equivalent rewrite.
pub(in crate::analysis) fn change_is_invisible_through_wrapper(
    stand_in: &FunctionSummary,
    before: &str,
    after: &str,
    tests: &[&TestSummary],
    (original, owner_separates): (&FunctionSummary, bool),
    helpers: Option<&FoldHelpers>,
    index: Option<&RustIndex>,
) -> Option<InvisibilityReason> {
    change_is_invisible_given(
        stand_in,
        before,
        after,
        tests,
        ReceiverReadings {
            helpers,
            ..ReceiverReadings::default()
        },
        (original, owner_separates),
        index,
    )
}

/// Both versions of the free function text `current`, read for the fold: the
/// payloads of one shared constructor when both have it, else the texts.
struct FoldedVersions {
    current: OwnerFold,
    baseline: OwnerFold,
    /// The width a peeled boolean payload is held to (#16400).
    bool_operand_range: Option<(i128, i128)>,
    /// Whether one shared constructor was peeled off both versions (#15414).
    peeled: bool,
    /// Early exits a witness must get past to reach the payload (#22612).
    guards: Option<guarded_tail::Guards>,
}

/// The versions of `owner` with `after` in place and with `before` in place,
/// or `None` when `after` is not found exactly once or a version is not read.
fn owner_versions(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    helpers: Option<&FoldHelpers>,
    index: &RustIndex,
) -> Option<FoldedVersions> {
    // #19705: a byte literal in the owner is the `u8` integer it spells.
    if let Some((owner, before, after, _)) = byte_literal::read_in_change(owner, before, after, &[])
    {
        return owner_versions(&owner, &before, &after, helpers, index);
    }
    let current = owner.body.as_str();
    if before == after || current.matches(after).count() != 1 {
        return None;
    }
    folded_versions(
        current,
        &current.replacen(after, before, 1),
        helpers,
        owner,
        Some(index),
    )
}

/// #20135: whether the changed owner and its baseline return different values
/// at some input of a small grid, so the change is not an equivalent rewrite.
pub(in crate::analysis) fn versions_differ_somewhere(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    helpers: Option<&FoldHelpers>,
    index: &RustIndex,
) -> bool {
    owner_versions(owner, before, after, helpers, index).is_some_and(|versions| {
        versions_differ_on_grid(
            &versions.current,
            &versions.baseline,
            versions.guards.as_ref(),
            i128::MIN,
        )
    })
}

/// #20135: whether the changed owner and its baseline return one value at
/// `arguments`, each a closed integer expression. `false` when either version
/// or an argument is not read, or when the result is a bare boolean, which
/// the fold holds to no operand width.
pub(in crate::analysis) fn versions_agree_at_arguments(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    arguments: &[String],
    helpers: Option<&FoldHelpers>,
    index: &RustIndex,
) -> bool {
    let Some(versions) = owner_versions(owner, before, after, helpers, index) else {
        return false;
    };
    let (Some(current_values), Some(baseline_values)) = (
        versions.current.call_values(arguments),
        versions.baseline.call_values(arguments),
    ) else {
        return false;
    };
    match (
        versions.current.at(None, &current_values),
        versions.baseline.at(None, &baseline_values),
    ) {
        (Some(Folded::Scalar(Value::Bool(_))), _) if versions.bool_operand_range.is_none() => false,
        (Some(changed), Some(unchanged)) => changed == unchanged,
        _ => false,
    }
}

/// [`change_is_invisible_at_receiver`]; `separates_elsewhere` says the caller
/// has already shown that the change is not an equivalent rewrite. The caller
/// has also checked that the owner's file keeps the primitive integer names.
fn change_is_invisible_given(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    tests: &[&TestSummary],
    receiver: ReceiverReadings<'_>,
    (original, separates_elsewhere): (&FunctionSummary, bool),
    index: Option<&RustIndex>,
) -> Option<InvisibilityReason> {
    // #19705: a byte literal in the owner or in a test is the `u8` integer
    // it spells; the reading below runs once on the rewritten texts, with
    // the same receiver readings.
    // #21280: so is a `char` the owner takes, read as its code point.
    let reads_chars = char_literal::takes_char(owner.body.as_str());
    if let Some((owner, before, after, tests)) =
        byte_literal::read_in_change(owner, before, after, tests)
            .or_else(|| char_literal::read_in_change(owner, before, after, tests))
    {
        let tests: Vec<&TestSummary> = tests.iter().collect();
        let old_owner = receiver
            .old_owner
            .map(|old| read_quoted_literals(old, reads_chars).unwrap_or_else(|| old.to_string()));
        return change_is_invisible_given(
            &owner,
            &before,
            &after,
            &tests,
            ReceiverReadings {
                old_owner: old_owner.as_deref(),
                ..receiver
            },
            (original, separates_elsewhere),
            index,
        );
    }
    let ReceiverReadings {
        discriminants,
        constructors,
        helpers,
        old_owner,
    } = receiver;
    // #20262: a struct or array literal tail is read one leaf at a time, and
    // each assertion only on the leaves it projects. Read below, and only
    // where the owner's inputs are not a receiver's discriminants.
    let composite_helpers = helpers;
    let composite_tail = std::cell::OnceCell::new();
    let plain_drop = std::cell::OnceCell::new();
    let current = owner.body.as_str();
    if tests.is_empty() || before == after || current.matches(after).count() != 1 {
        return None;
    }
    let baseline = old_owner.map_or_else(|| current.replacen(after, before, 1), str::to_string);
    // #20229: an owner that calls itself is run again at each such call.
    // Both versions must read that way, or neither does. Assertions that are
    // not equalities keep the owner as it is written.
    let (written_current, written_baseline) = (current, baseline.clone());
    let recursive = (discriminants.is_none() && helpers.is_some_and(FoldHelpers::reads_self_calls))
        .then(|| {
            recursive_owner::fold_form(owner, current)
                .zip(recursive_owner::fold_form(owner, &baseline))
        })
        .flatten()
        // A payload peeled out of a wrapper is not the owner's value, so the
        // owner's calls of itself cannot be read through it. A guarded
        // self call can still fold as whole branches here. The guarded
        // peel itself refuses self calls in either version (#22612).
        .filter(|(current_form, baseline_form)| {
            shared_constructor_payloads(current, &baseline).is_none()
                && shared_constructor_payloads(current_form, baseline_form).is_none()
        })
        .map(|forms| (forms, FoldHelpers::for_self_calls(&owner.name)));
    let (current, baseline, helpers) = match &recursive {
        Some(((current, baseline), own)) => (current.as_str(), baseline.clone(), Some(own)),
        None => (current, baseline, helpers),
    };
    // #17347: a receiver used only as its discriminant is one integer
    // parameter; both versions must read that way or neither does.
    let discriminant_forms = discriminants.and_then(|discriminants| {
        let current = enum_cast_receiver::discriminant_function(current, discriminants)?;
        let baseline = enum_cast_receiver::discriminant_function(&baseline, discriminants)?;
        Some((discriminants, current, baseline))
    });
    let (discriminants, current, baseline) = match &discriminant_forms {
        Some((discriminants, current, baseline)) => {
            (Some(*discriminants), current.as_str(), baseline.clone())
        }
        None => (None, current, baseline),
    };
    // An equivalent rewrite (`x * 3` to `3 * x`) is invisible to every test
    // too, but "no input reaches a difference" would send the reader after a
    // test that cannot exist. The change must differ somewhere: a small input
    // grid has to find a call at which the two bodies fold to different values.
    let FoldedVersions {
        current: current_fold,
        baseline: baseline_fold,
        bool_operand_range,
        peeled: peeled_payload,
        guards,
    } = folded_versions(current, &baseline, helpers, original, index)?;
    let versions_differ = match discriminants {
        // #17347: a receiver's inputs are its variants, so the change must
        // differ at a declared discriminant, not merely at some integer.
        Some(discriminants) => discriminants.values().any(|value| {
            guards
                .as_ref()
                .is_none_or(|guards| guards.reaches_tail(&[value]))
                && matches!(
                    (current_fold.at(None, &[value]), baseline_fold.at(None, &[value])),
                    (Some(changed), Some(unchanged)) if changed != unchanged
                )
        }),
        None => match composite_tail
            .get_or_init(|| CompositeTail::of_versions(current, &baseline, composite_helpers))
        {
            Some(composite) => composite.versions_differ(versions_differ_on_small_inputs),
            None => {
                versions_differ_on_grid(&current_fold, &baseline_fold, guards.as_ref(), i128::MIN)
            }
        },
    };
    if !separates_elsewhere && !versions_differ {
        return None;
    }
    let composite = composite_tail.get().and_then(Option::as_ref);
    // A related test that never names the owner exercises it through no call
    // the fold could miss (a helper that calls it makes the owner have other
    // callers, which the caller checks), so it neither blocks nor supports
    // the reading; at least one test must name the owner.
    // #17956: the owner's name in a comment, an assertion message or a
    // `println!` string is prose, not a call. Mentions are counted on the
    // body with comment and string contents erased, so prose can neither
    // make a test "name" the owner nor break the one-call-per-assertion
    // count below.
    let naming_tests = tests
        .iter()
        .filter(|test| code_name_tokens(test.body.as_str(), &owner.name) > 0);
    naming_tests.clone().next()?;
    // A mixture of equality and relational assertions reads as relational:
    // "the same truth value on both versions" holds for every member, while
    // "no input reaches a difference" does not survive a relational
    // assertion that calls the owner at two different inputs.
    let mut relational_seen = false;
    let mut bound_inputs_zero = None;
    let multiplier_type = std::cell::OnceCell::new();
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
                // #17347: a relational assertion is not read at a variant.
                Some(_) if discriminants.is_some() => return None,
                Some(relational) => {
                    if !relational.truth_unchanged(written_current, &written_baseline) {
                        return None;
                    }
                    relational_seen = true;
                    relational_mentions += relational.owner_calls;
                }
                None if oracle_participates_in_invisibility(&oracle.text) => {
                    equality_assertions.push(oracle);
                }
                None => {}
            }
        }
        let resolved: Vec<Vec<ResolvedOperand>> = equality_assertions
            .iter()
            .map(|oracle| match composite {
                Some(_) => projected_operands(&oracle.text, test.body.as_str()),
                None => invisibility_operands(&oracle.text, test.body.as_str()),
            })
            .collect();
        // A part read through a binding says nothing about the rest of it, so
        // the assertions must be the only readers of such a binding.
        if !projected_bindings_are_only_asserted(test.body.as_str(), &resolved) {
            return None;
        }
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
        // #19069: an owner call whose value is discarded for certain is not a
        // call an assertion reads, and cannot separate the versions unless it
        // panics on one of them; the fold must complete on both at its inputs.
        let discarded_mentions = if discriminants.is_none() && !current_fold.has_receiver() {
            discarded_owner_call_mentions(test, &owner.name, &current_fold, &baseline_fold)
        } else {
            0
        };
        if code_name_tokens(test.body.as_str(), &owner.name)
            != resolved_mentions + relational_mentions + discarded_mentions
        {
            return None;
        }
        let mut assertions = resolved.iter().zip(equality_assertions);
        let all_fold_equal = assertions.all(|(operands, oracle)| {
            let mut holding = operands
                .iter()
                .filter(|operand| count_name_tokens(&operand.text, &owner.name) > 0);
            let (Some(held), None) = (holding.next(), holding.next()) else {
                return false;
            };
            let expanded_operand =
                let_bound_method_operand(held.text.as_str(), test.body.as_str(), &oracle.text);
            let actual = expanded_operand.as_str();
            let mentions = count_name_tokens(actual, &owner.name);
            if mentions > 1 && discriminants.is_none() && !current_fold.has_receiver() {
                // #19069: a nested owner call (`owner(owner(0))`) folds the
                // inner call first, each version through its own body.
                return match (
                    fold_nested_owner_call(actual, &owner.name, &current_fold),
                    fold_nested_owner_call(actual, &owner.name, &baseline_fold),
                ) {
                    (Some(Folded::Scalar(Value::Bool(_))), _) if bool_operand_range.is_none() => {
                        false
                    }
                    (Some(changed), Some(unchanged)) => changed == unchanged,
                    _ => false,
                };
            }
            if mentions != 1 {
                return false;
            }
            // Invisibility only: equal owner values at the literal arguments
            // give equal results through any one-argument wrapper
            // (`block_on(owner(..))`), so reading through it can only
            // withhold credit, never grant it.
            let read = match self_type.filter(|_| current_fold.has_receiver()) {
                _ if discriminants.is_some() => discriminants
                    .and_then(|discriminants| {
                        discriminants.variant_call_argument(actual, &owner.name)
                    })
                    .map(|value| (None, vec![value.to_string()])),
                Some(self_type) => receiver_call(actual, self_type, &owner.name, constructors)
                    .map(|(receiver, arguments)| (Some(receiver), arguments)),
                None => {
                    invisible_call_arguments(actual, &owner.name).map(|arguments| (None, arguments))
                }
            };
            // #20262: a wrapper may reorder or remap the parts of a literal
            // result (`rev(owner(..))[0]`), so a part read off the wrapper's
            // value is not the same part of the owner's literal. Only an
            // unprojected operand keeps the wrapper reading there: equal whole
            // values stay equal through the wrapper.
            let read = match composite {
                Some(_)
                    if !held.projection.is_empty()
                        && !(self_type.is_some() && current_fold.has_receiver()) =>
                {
                    owner_call_arguments(actual, &owner.name)
                        .or_else(|| qualified_owner_call_arguments(actual, &owner.name))
                        .map(|arguments| (None, arguments))
                }
                _ => read,
            };
            let Some((receiver, call_arguments)) = read else {
                // #17872: the call sits inside other arithmetic
                // (`owner(100).max(5)`, `owner(100) * 0`). The assertion
                // compares that whole operand, so fold it at each version's
                // owner value.
                let collapsed = !peeled_payload
                    && transformed_operand_folds_equal(
                        actual,
                        &owner.name,
                        written_current,
                        &current_fold,
                        &baseline_fold,
                    );
                // The owner's own value may differ at this input; it is the
                // asserted operand that does not. The value-equality wording
                // would misstate that, so it takes the assertion-outcome one.
                relational_seen |= collapsed;
                return collapsed;
            };
            let receiver_baseline = match (
                receiver.as_ref(),
                self_type,
                constructors.and_then(ReceiverConstructors::before_change),
            ) {
                (Some(_current), Some(self_type), Some(baseline_constructors)) => {
                    let Some((baseline_receiver, _)) = receiver_call(
                        actual,
                        self_type,
                        &owner.name,
                        Some(baseline_constructors),
                    ) else {
                        return false;
                    };
                    Some(baseline_receiver)
                }
                (Some(current), _, None) => Some(current.clone()),
                (Some(_), None, Some(_)) => return false,
                (None, _, _) => None,
            };
            // #17956: `let n = 0; assert_eq!(owner(n), 0)` is the call
            // `owner(0)`.
            let call_arguments =
                let_bound_argument::with_let_bound_literals(test.body.as_str(), call_arguments);
            // #20188: `const A: u32 = 2;` beside `owner(A, A)` is `owner(2, 2)`.
            let call_arguments =
                const_argument::with_test_file_constants(test, index, call_arguments);
            // An argument neither version flattens may be a bound spelling of
            // an absorbing zero (#17988). `None` leaves the call to the row
            // table reading below.
            let bound = 'bound: {
                if current_fold.call_values(&call_arguments).is_some()
                    && baseline_fold.call_values(&call_arguments).is_some()
                {
                    break 'bound None;
                }
                // A spelling such as `let i = 0; f(i)` carries the same
                // absorbing zero as `f(0)`. A table contributes every row.
                // Keep an unread row distinct from a row known to be zero.
                let [input] = call_arguments.as_slice() else {
                    break 'bound None;
                };
                let Some(ty) =
                    multiplier_type.get_or_init(|| changed_multiplier_type(owner, before, after))
                else {
                    break 'bound None;
                };
                let Some(tokens) = tokenize(input) else {
                    break 'bound None;
                };
                let inputs = match tokens.as_slice() {
                    // `.iter()` hands a `for_each` closure references, so a
                    // borrowed row reaches the owner as `*i` (#14215).
                    [Token::Ident(name)] | [Token::Symbol("*"), Token::Ident(name)] => {
                        bound_multiplier_inputs(test, name, actual, oracle.line, ty, index)
                    }
                    [Token::Ident(_), Token::Symbol("("), Token::Symbol(")")] => {
                        BoundInputs::Unread
                    }
                    // A block such as `{ return; 4 }` can skip the call
                    // itself. Execution has its own evidence for that shape.
                    _ => break 'bound None,
                };
                // An input that is not read says nothing by itself: a `const`,
                // a reassigned local or a destructured tuple may hold any
                // value. Only an asserted product of zero places a zero at the
                // call, because a nonzero expected value cannot hold at both
                // factors: there the versions are separated, whatever a row
                // table would read. Table rows carry their own expected column.
                let expected_product = || {
                    // A wrapper's zero is not the product's: `12 - f(i)`
                    // is zero at a nonzero product. Only an assertion on
                    // the owner call itself carries the inference.
                    if owner_call_arguments(actual, &owner.name).is_none()
                        && qualified_owner_call_arguments(actual, &owner.name).is_none()
                    {
                        return None;
                    }
                    let mut expected = operands
                        .iter()
                        .map(|operand| operand.text.as_str())
                        .filter(|operand| count_name_tokens(operand, &owner.name) == 0);
                    let (Some(expected), None) = (expected.next(), expected.next()) else {
                        return None;
                    };
                    multiplier_literal(expected, ty)
                };
                match inputs {
                    BoundInputs::Zero => {
                        bound_inputs_zero.get_or_insert(true);
                        Some(true)
                    }
                    BoundInputs::Separated => Some(false),
                    BoundInputs::Unread => match expected_product() {
                        Some(0) => {
                            bound_inputs_zero = Some(false);
                            Some(true)
                        }
                        Some(_) => Some(false),
                        None => None,
                    },
                    BoundInputs::UnreadRow => {
                        bound_inputs_zero = Some(false);
                        Some(true)
                    }
                }
            };
            if let Some(invisible) = bound {
                return invisible;
            }
            // #19523: a call whose arguments are columns of a constant-row
            // table runs once per row, so the versions are invisible only
            // when every row folds equal (`for (q, e) in [(0, 0)] {
            // assert_eq!(dbl(q), e) }`).
            let Some(runs) = table_runs(test, &call_arguments) else {
                return false;
            };
            runs.iter().all(|call_arguments| {
                if let Some(composite) = composite {
                    // A wrapper peeled off the owner's own tail
                    // (`rev([0, a + b])`) may move the parts as well, so a
                    // projected part is not that part of the literal.
                    if peeled_payload && !held.projection.is_empty() {
                        return false;
                    }
                    let agrees =
                        composite.agrees_at(&held.projection, receiver.as_ref(), call_arguments);
                    // A part the assertion does not read still reaches the
                    // value's destructor, which may fail on one version only.
                    // An unreadable workspace keeps the earlier reading.
                    if agrees == Some(true)
                        && !*plain_drop.get_or_init(|| {
                            index.is_some_and(|index| {
                                !super::names_non_plain_drop_type(owner, after, index)
                                    && !crate::analysis::classify::workspace_has_uncapitalised_non_plain_drop(index)
                            })
                        })
                    {
                        return false;
                    }
                    // Values that differ outside the asserted part take the
                    // assertion-outcome wording, not the equal-value one.
                    relational_seen |= agrees == Some(true);
                    return agrees.is_some();
                }
                // #14840: each version flattens a record literal argument
                // into the fields it reads.
                let (Some(current_values), Some(baseline_values)) = (
                    current_fold.call_values(call_arguments),
                    baseline_fold.call_values(call_arguments),
                ) else {
                    return false;
                };
                match (
                    current_fold.at(receiver.as_ref(), &current_values),
                    baseline_fold.at(
                        receiver_baseline.as_ref().or(receiver.as_ref()),
                        &baseline_values,
                    ),
                ) {
                    // A bare boolean result stays unread here, as before; a
                    // peeled boolean payload is read only under its
                    // parameters' shared width guard (#16400).
                    (Some(Folded::Scalar(Value::Bool(_))), _) if bool_operand_range.is_none() => {
                        false
                    }
                    (Some(changed), Some(unchanged)) => changed == unchanged,
                    _ => false,
                }
            })
        });
        if !all_fold_equal {
            return None;
        }
    }
    Some(match (bound_inputs_zero, relational_seen) {
        (Some(false), _) => InvisibilityReason::BoundMultiplierInput {
            every_input_zero: false,
        },
        (_, true) => InvisibilityReason::RelationalTruthUnchanged,
        (Some(true), _) => InvisibilityReason::BoundMultiplierInput {
            every_input_zero: true,
        },
        (None, _) => InvisibilityReason::SameValueAtEveryAssertedInput,
    })
}

/// `current` and `baseline` read for the fold; see [`FoldedVersions`].
fn folded_versions(
    current: &str,
    baseline: &str,
    helpers: Option<&FoldHelpers>,
    original: &FunctionSummary,
    index: Option<&RustIndex>,
) -> Option<FoldedVersions> {
    // An owner whose whole body is one shared constructor around the changed
    // payload (`Ok(x * 2)` to `Ok(x * 3)`) returns equal values exactly when
    // the payloads are equal, so the equality reading folds the payloads
    // (#15414). Relational assertions keep the unpeeled bodies.
    // #20528, #22612: compare guarded payloads at the pin, but retain the
    // guards when looking for a call that tells the versions apart.
    let (peeled, guards) = match shared_constructor_payloads(current, baseline) {
        Some(payloads) => (Some(payloads), None),
        None => guarded_tail::shared_payloads(current, baseline, original, index).unzip(),
    };
    // #16400: a peeled boolean payload (`Some(x >= 0)` to `Some(x > 0)`) is
    // read like any other payload: equal payloads under the one shared
    // constructor are equal values. An unwrapped bare boolean result stays
    // unread below.
    // The rebuilt `-> bool` names no integer width, so the peeled payload's
    // intermediates are held to the parameters' one shared declared width;
    // without one the peeled boolean stays unread like a bare one.
    // #21148: an unwrapped `-> bool` owner is read the same way, under the
    // same guard: its parameters' one shared declared integer width.
    let (bool_current, bool_baseline) = peeled.as_ref().map_or(
        (current, baseline),
        |(current_payload, baseline_payload)| (current_payload.as_str(), baseline_payload.as_str()),
    );
    let bool_operand_range = bool_payload_operand_range(bool_current).and_then(|range| {
        (bool_payload_operand_range(bool_baseline) == Some(range)).then_some(range)
    });
    let peeled_payload = peeled.is_some();
    let (current_value, baseline_value) =
        peeled.unwrap_or_else(|| (current.to_string(), baseline.to_string()));
    // #15272: a method called on a record literal of its self type is read
    // through the receiver's fields, and a tuple tail per component.
    let (current_fold, baseline_fold) =
        OwnerFold::read(&current_value).zip(OwnerFold::read(&baseline_value))?;
    // #18353: a bare call to a resolved helper folds through the helper's
    // own text, when the name means that helper in both versions. The
    // relational reading keeps folding without helpers.
    let helpers = helpers
        .map(|helpers| helpers.called_only_in(&[&current_value, &baseline_value]))
        .unwrap_or_default();
    Some(FoldedVersions {
        current: current_fold
            .with_operand_range(bool_operand_range)
            .with_helpers(helpers.clone()),
        baseline: baseline_fold
            .with_operand_range(bool_operand_range)
            .with_helpers(helpers),
        bool_operand_range,
        peeled: peeled_payload,
        guards,
    })
}

/// The sole primitive integer parameter of a whole-tail product whose
/// literal factor changed. Other unread calls retain the existing fold.
fn changed_multiplier_type(owner: &FunctionSummary, before: &str, after: &str) -> Option<String> {
    if !before.contains('*') || !after.contains('*') {
        return None;
    }
    let parse = crate::analysis::syntax::parse_clean_source_file_memoized(&owner.body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let parameters = function.param_list()?;
    let mut params = parameters.params();
    let param = params.next()?;
    if parameters.self_param().is_some() || params.next().is_some() {
        return None;
    }
    let ast::Pat::IdentPat(pattern) = param.pat()? else {
        return None;
    };
    let name = pattern.name()?;
    let ty = param.ty()?.syntax().text().to_string();
    declared_integer_range(&ty)?;
    let body = function.body()?.stmt_list()?;
    if body.statements().next().is_some()
        || body.tail_expr()?.syntax().text().to_string().trim() != after.trim()
    {
        return None;
    }
    let factor = |expression| match tokenize(expression)?.as_slice() {
        [Token::Ident(operand), Token::Symbol("*"), Token::Int(value)]
        | [Token::Int(value), Token::Symbol("*"), Token::Ident(operand)]
            if operand.as_str() == name.text() =>
        {
            Some(*value)
        }
        _ => None,
    };
    (factor(before)? != factor(after)?).then_some(ty)
}

/// What the values supplied to a multiplier's argument establish.
enum BoundInputs {
    /// Every supplied value is zero.
    Zero,
    /// At least one supplied value is a known nonzero, even beside an
    /// unread row.
    Separated,
    /// A table supplies the input and a row's cell is not read.
    UnreadRow,
    /// No binding of the input is read.
    Unread,
}

/// The values supplied to the named argument at `call`.
fn bound_multiplier_inputs(
    test: &TestSummary,
    name: &str,
    call: &str,
    line: usize,
    ty: &str,
    index: Option<&RustIndex>,
) -> BoundInputs {
    bound_multiplier_inputs_at(test, name, call, line, ty, index).unwrap_or(BoundInputs::Unread)
}

fn bound_multiplier_inputs_at(
    test: &TestSummary,
    name: &str,
    call: &str,
    line: usize,
    ty: &str,
    index: Option<&RustIndex>,
) -> Option<BoundInputs> {
    let at = single_occurrence(&test.body, call).or_else(|| {
        // Repeated calls may sit in different scopes. Use the assertion's
        // source line only when it identifies a single occurrence.
        let mut occurrences = test.body.match_indices(call).filter(|(offset, _)| {
            test.start_line + line_of_offset(&test.body, *offset) - 1 == line
        });
        let (position, _) = occurrences.next()?;
        occurrences.next().is_none().then_some(position)
    })?;
    if crate::analysis::syntax::earlier_macro_takes_binding(&test.body, name, at) {
        return None;
    }
    let source = || {
        crate::analysis::rust_index::find_file_facts(index?, &test.file)
            .map(|facts| facts.data().source.as_ref())
    };
    if let Some(column) =
        crate::analysis::syntax::table_input_column_around(&test.body, name, at, source)
    {
        let mut inputs = BoundInputs::Zero;
        for cell in column {
            match cell
                .as_deref()
                .and_then(|text| multiplier_literal(text, ty))
            {
                Some(0) => {}
                Some(_) => return Some(BoundInputs::Separated),
                None => inputs = BoundInputs::UnreadRow,
            }
        }
        return Some(inputs);
    }
    // Rows that are not readable still supply the input: an array that
    // may exit while it is built never reaches the assertion.
    if crate::analysis::syntax::table_binds_input_around(&test.body, name, at) {
        return Some(BoundInputs::UnreadRow);
    }
    // The let reader checks sole immutable ownership, while the anchored
    // initializer also checks source order, scope and intervening writes.
    if !crate::analysis::value_resolution::test_has_one_immutable_let_before(&test.body, name, at) {
        return None;
    }
    let initializer = let_initializer_at(&test.body, name, Some(at))?;
    let value = multiplier_literal(&initializer, ty).or_else(|| {
        // Unsuffixed integer arithmetic inherits the parameter's type. Refuse
        // casts, methods, suffixes and any intermediate outside that width.
        initializer
            .chars()
            .all(|ch| ch.is_ascii_digit() || ch.is_ascii_whitespace() || "+-*/%()".contains(ch))
            .then_some(())?;
        fold_expression_with_width(
            &initializer,
            &BTreeMap::new(),
            Some(declared_integer_range(ty)?),
        )
    })?;
    Some(if value == 0 {
        BoundInputs::Zero
    } else {
        BoundInputs::Separated
    })
}

/// Read a single Rust integer literal with its radix, suffix and sign.
fn multiplier_literal(text: &str, ty: &str) -> Option<i128> {
    let parsed = parse_clean_expression(text)?;
    let (expr, negative) = match strip_parens(parsed)? {
        ast::Expr::PrefixExpr(prefix)
            if prefix.op_kind() == Some(ast::UnaryOp::Neg) && ty.starts_with('i') =>
        {
            (strip_parens(prefix.expr()?)?, true)
        }
        other => (other, false),
    };
    let ast::Expr::Literal(literal) = expr else {
        return None;
    };
    let ast::LiteralKind::IntNumber(number) = literal.kind() else {
        return None;
    };
    if number.suffix().is_some_and(|suffix| suffix != ty) {
        return None;
    }
    let magnitude = i128::try_from(number.value().ok()?).ok()?;
    let value = if negative {
        magnitude.checked_neg()?
    } else {
        magnitude
    };
    let (low, high) = declared_integer_range(ty)?;
    (low..=high).contains(&value).then_some(value)
}

/// The argument lists a call runs with (#19523): the call's own arguments
/// when none is a column of a constant-row table, otherwise one list per row
/// with each table column replaced by its cell. `None` when the columns
/// disagree on the row count or no row runs.
fn table_runs(test: &TestSummary, arguments: &[String]) -> Option<Vec<Vec<String>>> {
    // #20229: a local that holds a literal or a column stands for it.
    let arguments: Vec<String> = arguments
        .iter()
        .map(|argument| {
            row_argument::through_local(test.body.as_str(), argument)
                .unwrap_or_else(|| argument.clone())
        })
        .collect();
    let arguments = arguments.as_slice();
    let columns: Vec<Option<Vec<String>>> = arguments
        .iter()
        .map(|argument| {
            crate::analysis::syntax::constant_table_column(
                test.body.as_str(),
                crate::analysis::syntax::dereferenced_identifier(argument),
            )
            // #20229: the same rows, read one step further.
            .or_else(|| row_argument::column(test.body.as_str(), argument))
        })
        .collect();
    let Some(rows) = columns.iter().flatten().map(Vec::len).max() else {
        return Some(vec![arguments.to_vec()]);
    };
    if rows == 0 || columns.iter().flatten().any(|column| column.len() != rows) {
        return None;
    }
    Some(
        (0..rows)
            .map(|row| {
                arguments
                    .iter()
                    .zip(&columns)
                    .map(|(argument, column)| match column {
                        Some(column) => column[row].clone(),
                        None => argument.clone(),
                    })
                    .collect()
            })
            .collect(),
    )
}

/// #17872: whether `actual`, an operand holding one bare owner call inside
/// other arithmetic (`owner(100).max(5)`), folds to the same value at both
/// versions' owner value. `false` when the operand is not that shape or
/// anything does not fold.
fn transformed_operand_folds_equal(
    actual: &str,
    owner_name: &str,
    owner_text: &str,
    current_fold: &OwnerFold,
    baseline_fold: &OwnerFold,
) -> bool {
    if current_fold.has_receiver() || baseline_fold.has_receiver() {
        return false;
    }
    let Some((call_arguments, operand_function)) =
        transformed_call::transformed_owner_call(actual, owner_name, owner_text)
    else {
        return false;
    };
    let value_at = |fold: &OwnerFold| {
        let values = fold.call_values(&call_arguments)?;
        let Folded::Scalar(Value::Int(value)) = fold.at(None, &values)? else {
            return None;
        };
        fold_function_value(&operand_function, &[value])
    };
    match (value_at(current_fold), value_at(baseline_fold)) {
        (Some(changed), Some(unchanged)) => changed == unchanged,
        _ => false,
    }
}

/// #18183: the transformed operand's folded value on each version, when it
/// folds on both.
fn transformed_operand_fold_values(
    actual: &str,
    owner_name: &str,
    owner_text: &str,
    current_fold: &OwnerFold,
    baseline_fold: &OwnerFold,
) -> Option<(Value, Value)> {
    if current_fold.has_receiver() || baseline_fold.has_receiver() {
        return None;
    }
    let (call_arguments, operand_function) =
        transformed_call::transformed_owner_call(actual, owner_name, owner_text)?;
    let value_at = |fold: &OwnerFold| {
        let values = fold.call_values(&call_arguments)?;
        let Folded::Scalar(Value::Int(value)) = fold.at(None, &values)? else {
            return None;
        };
        fold_function_value(&operand_function, &[value])
    };
    Some((value_at(current_fold)?, value_at(baseline_fold)?))
}

/// #17872: whether one equality assertion compares the owner's result only
/// through arithmetic that gives the same value on the baseline and on the
/// change (`assert_eq!(size(100).max(5), 5)` when `size(100)` moves from 1
/// to 2). Such an assertion passes on both versions, so relative to this
/// change it observes nothing even though it calls the owner at an input
/// where the versions differ.
///
/// `after` is the changed expression and `before` its baseline text; the
/// owner must hold `after` exactly once. Withholding only: any shape that
/// does not fold (a receiver, a second owner call, a non-integer return, a
/// same-name item or import in the test body) answers `false` and keeps the
/// assertion's reading.
pub(in crate::analysis) fn asserted_operand_collapses_change(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    test: &TestSummary,
    oracle_text: &str,
    rebind_a_read_name: &dyn Fn(bool) -> bool,
) -> bool {
    // #20202: the text fold reads one integer-typed operand that spells the
    // call; the evaluated reading also reads a `let` the operand names, a cast
    // and a rendered value.
    text_fold_collapses_change(owner, before, after, test, oracle_text)
        || asserted_operand_hides_change(
            owner,
            &[],
            Some((before, after)),
            test,
            oracle_text,
            OperandFiles {
                helper_ignores_argument: &|_| false,
                rebind_a_read_name,
            },
        )
}

fn text_fold_collapses_change(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    test: &TestSummary,
    oracle_text: &str,
) -> bool {
    let current = owner.body.as_str();
    if before == after || current.matches(after).count() != 1 {
        return false;
    }
    if count_name_tokens(oracle_text, &owner.name) == 0
        || test
            .let_bindings
            .iter()
            .any(|binding| binding.name == owner.name)
        || body_declares_same_name_fn(test, &owner.name)
        || body_imports_same_name(test, &owner.name)
    {
        return false;
    }
    let baseline = current.replacen(after, before, 1);
    let Some((current_fold, baseline_fold)) =
        OwnerFold::read(current).zip(OwnerFold::read(&baseline))
    else {
        return false;
    };
    let operands = invisibility_operands(oracle_text, test.body.as_str());
    let mut holding = operands
        .iter()
        .map(|operand| operand.text.as_str())
        .filter(|operand| count_name_tokens(operand, &owner.name) > 0);
    let (Some(actual), None) = (holding.next(), holding.next()) else {
        return false;
    };
    transformed_operand_folds_equal(actual, &owner.name, current, &current_fold, &baseline_fold)
}

/// #18183: whether this assertion is a boolean integer sign test of the
/// owner's result (`assert!((owner(..) - 2).is_negative())` or its
/// `assert_eq!(.., true/false)` twin) whose folded answer differs on the
/// baseline and on the change, so the test passes on one version and fails
/// on the other. Granting only under a completed both-versions fold: any
/// shape that does not fold, is not a trailing `is_positive`/`is_negative`,
/// or folds to the same boolean on both versions answers `false`.
pub(in crate::analysis) fn asserted_operand_separates_change(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    test: &TestSummary,
    oracle_text: &str,
) -> bool {
    let current = owner.body.as_str();
    if before == after || current.matches(after).count() != 1 {
        return false;
    }
    let baseline = current.replacen(after, before, 1);
    sign_test_outcomes(owner, &baseline, test, oracle_text)
        .is_some_and(|(changed, unchanged)| changed != unchanged)
}

/// Whether the integer sign test `oracle_text` holds on `owner`'s current text
/// and on `baseline`, in that order. `None` for any other assertion and
/// whenever a fold does not complete.
fn sign_test_outcomes(
    owner: &FunctionSummary,
    baseline: &str,
    test: &TestSummary,
    oracle_text: &str,
) -> Option<(bool, bool)> {
    if test
        .let_bindings
        .iter()
        .any(|binding| binding.name == owner.name)
        || body_declares_same_name_fn(test, &owner.name)
        || body_imports_same_name(test, &owner.name)
    {
        return None;
    }
    // The asserted operand and the boolean it must equal: the `assert!`
    // condition, or the owner-holding side of an `assert_eq!` against a
    // boolean literal.
    let (actual, expected) = if let Some((condition, negated)) = boolean_assertion_call(oracle_text)
    {
        let resolved = resolve_operands(vec![condition], oracle_text, test.body.as_str());
        let mut holding = resolved
            .iter()
            .map(|operand| operand.text.as_str())
            .filter(|operand| count_name_tokens(operand, &owner.name) > 0);
        let (Some(actual), None) = (holding.next(), holding.next()) else {
            return None;
        };
        (actual.to_string(), !negated)
    } else {
        let (asserts_inequality, _) = equality_assertion_shape(oracle_text)?;
        if asserts_inequality {
            return None;
        }
        let operands = invisibility_operands(oracle_text, test.body.as_str());
        let expected = operands
            .iter()
            .find_map(|operand| match operand.text.trim() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            })?;
        let mut holding = operands
            .iter()
            .map(|operand| operand.text.as_str())
            .filter(|operand| count_name_tokens(operand, &owner.name) > 0);
        let (Some(actual), None) = (holding.next(), holding.next()) else {
            return None;
        };
        (actual.to_string(), expected)
    };
    if !transformed_call::operand_is_integer_sign_test(&actual) {
        return None;
    }
    let current = owner.body.as_str();
    let (current_fold, baseline_fold) = OwnerFold::read(current).zip(OwnerFold::read(baseline))?;
    match transformed_operand_fold_values(
        &actual,
        &owner.name,
        current,
        &current_fold,
        &baseline_fold,
    )? {
        (Value::Bool(changed), Value::Bool(unchanged)) => {
            Some((changed == expected, unchanged == expected))
        }
        _ => None,
    }
}

/// The first integer sign test among `tests` that `eligible` accepts, holds on `owner`
/// and fails with `baseline` in its place (#13453). The credit above only asks that the
/// two answers differ, which a test that fails on the change also gives.
pub(in crate::analysis) fn sign_test_notices<'t>(
    owner: &FunctionSummary,
    baseline: &str,
    tests: &[&'t TestSummary],
    index: Option<&RustIndex>,
    mut eligible: impl FnMut(&TestSummary, &OracleFact) -> bool,
) -> Option<(&'t TestSummary, &'t OracleFact)> {
    tests.iter().find_map(|&test| {
        if test_outcome_unread(test, owner, index) {
            return None;
        }
        let unreached = unread_lines(test)?;
        test.assertions
            .iter()
            .filter(|oracle| {
                oracle
                    .line
                    .checked_sub(test.start_line)
                    .is_some_and(|offset| !unreached.contains(&offset))
            })
            .find(|oracle| {
                sign_test_outcomes(owner, baseline, test, &oracle.text) == Some((true, false))
                    && eligible(test, oracle)
            })
            .map(|oracle| (test, oracle))
    })
}

/// A case table, a shadowing binding or a same-name local fn makes the written
/// call name something the fold does not evaluate. An ignored test never runs,
/// so its assertions notice nothing; a `should_panic` test can pass on the old
/// version by panicking later, so a pinned assertion does not decide its
/// outcome.
fn test_outcome_unread(
    test: &TestSummary,
    owner: &FunctionSummary,
    index: Option<&RustIndex>,
) -> bool {
    case_row_bindings(test).is_some()
        || crate::analysis::classify::is_ignored(test)
        || super::is_should_panic(test)
        || owner_name_rebinds_in_test(test, owner, index)
}

/// The body lines, counted from the test's first, whose assertions read
/// nothing. An assertion in a literal-false block, an uncalled closure or after
/// a `return` stays in `assertions` for execution admission to refuse; it never
/// runs. A line with any dead code (`return; assert_eq!(..)`) reads nothing
/// too, and an unbalanced body reads nothing at all (`None`).
fn unread_lines(test: &TestSummary) -> Option<std::collections::BTreeSet<usize>> {
    crate::analysis::extract::lines_touching_unreached(test.body.as_str())
        .zip(deferred_lines(test))
        .map(|(mut unreached, deferred)| {
            unreached.extend(deferred);
            unreached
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
    index: Option<&RustIndex>,
) -> RangeChangeVisibility {
    let current = owner.body.as_str();
    if before == after || current.matches(after).count() != 1 {
        return RangeChangeVisibility::NotEstablished;
    }
    let baseline = current.replacen(after, before, 1);
    owner_change_visibility(owner, &baseline, tests, owner_has_other_callers, index)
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
    index: Option<&RustIndex>,
) -> RangeChangeVisibility {
    owner_change_visibility_at_receiver(
        owner,
        baseline,
        tests,
        owner_has_other_callers,
        None,
        index,
    )
}

/// The first assertion among `tests` that `eligible` accepts and that pins the
/// owner's exact current value at an input where the baseline returns another
/// one (#13453). That assertion passes on the change and fails on the
/// baseline. `None` when no accepted assertion is read that way, which does
/// not say that none of them notices the change.
pub(in crate::analysis) fn exact_separating_assertion<'t>(
    owner: &FunctionSummary,
    baseline: &str,
    tests: &[&'t TestSummary],
    index: Option<&RustIndex>,
    mut eligible: impl FnMut(&TestSummary, &OracleFact) -> bool,
) -> Option<(&'t TestSummary, &'t OracleFact)> {
    let mut found = None;
    change_visibility_where(
        owner,
        baseline,
        tests,
        true,
        None,
        index,
        &mut |test, oracle| {
            let accepted = eligible(test, oracle);
            if accepted {
                found = Some((test, oracle));
            }
            accepted
        },
    );
    found
}

/// [`owner_change_visibility`], also reading a method call on a receiver one
/// of the self type's own `constructors` builds from literals (#18865). A
/// receiver call is only ever read as agreeing, so the wider reading can
/// withhold credit and never grants it.
pub(in crate::analysis) fn owner_change_visibility_at_receiver(
    owner: &FunctionSummary,
    baseline: &str,
    tests: &[&TestSummary],
    owner_has_other_callers: bool,
    constructors: Option<&ReceiverConstructors>,
    index: Option<&RustIndex>,
) -> RangeChangeVisibility {
    // #21280: a `char` the owner takes is read as its code point.
    if let Some((read_owner, baseline, _, read_tests)) =
        char_literal::read_in_change(owner, baseline, "", tests)
    {
        let read_tests: Vec<&TestSummary> = read_tests.iter().collect();
        // The call is named as the test spells it: `f(',')`, not `f(44u32)`.
        let spelled = |call: String| {
            changed_condition::call_as_written(&call, &owner.name, tests).unwrap_or(call)
        };
        return match owner_change_visibility_at_receiver(
            &read_owner,
            &baseline,
            &read_tests,
            owner_has_other_callers,
            constructors,
            index,
        ) {
            RangeChangeVisibility::ExactInputSeparates(call) => {
                RangeChangeVisibility::ExactInputSeparates(spelled(call))
            }
            RangeChangeVisibility::InexactInputSeparates(call) => {
                RangeChangeVisibility::InexactInputSeparates(spelled(call))
            }
            RangeChangeVisibility::EveryAssertedInputAgrees(call) => {
                RangeChangeVisibility::EveryAssertedInputAgrees(spelled(call))
            }
            RangeChangeVisibility::NotEstablished => RangeChangeVisibility::NotEstablished,
        };
    }
    change_visibility_where(
        owner,
        baseline,
        tests,
        owner_has_other_callers,
        constructors,
        index,
        &mut |_, _| true,
    )
}

/// [`owner_change_visibility_at_receiver`], where `settles` may pass over an
/// exact assertion that separates the versions and let the reading go on.
fn change_visibility_where<'t>(
    owner: &FunctionSummary,
    baseline: &str,
    tests: &[&'t TestSummary],
    owner_has_other_callers: bool,
    constructors: Option<&ReceiverConstructors>,
    index: Option<&RustIndex>,
    settles: &mut dyn FnMut(&'t TestSummary, &'t OracleFact) -> bool,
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
    let read_call = |operand: &str, test_body: &str, oracle_text: &str| -> CallReading {
        let operand = let_bound_method_operand(operand, test_body, oracle_text);
        let read = || {
            if count_name_tokens(operand.as_str(), &owner.name) != 1 {
                return None;
            }
            let (current_fold, baseline_fold) = folds.as_ref()?;
            // Only the bare call, or the same call awaited: a wrapper
            // (`is_positive(owner(3))`) may map both results to one value,
            // so it never grants credit here.
            let trimmed = operand.trim();
            let called = trimmed.strip_suffix(".await").unwrap_or(trimmed);
            let mut path_qualified = false;
            let (receiver, arguments) = match self_type.filter(|_| current_fold.has_receiver()) {
                Some(self_type) => {
                    let (receiver, arguments) =
                        receiver_call(called, self_type, &owner.name, constructors)?;
                    (Some(receiver), arguments)
                }
                // #20204: `app::owner(100)` agrees where `owner(100)` does. The
                // path is not resolved here, so it is only read as agreeing.
                None => match owner_call_arguments(called, &owner.name) {
                    Some(arguments) => (None, arguments),
                    None => {
                        path_qualified = true;
                        (None, qualified_owner_call_arguments(called, &owner.name)?)
                    }
                },
            };
            let receiver_baseline = match (
                receiver.as_ref(),
                self_type,
                constructors.and_then(ReceiverConstructors::before_change),
            ) {
                (Some(_current), Some(self_type), Some(baseline_constructors)) => Some(
                    receiver_call(called, self_type, &owner.name, Some(baseline_constructors))?.0,
                ),
                (Some(current), _, None) => Some(current.clone()),
                (Some(_), None, Some(_)) => return None,
                (None, _, _) => None,
            };
            let changed =
                current_fold.at(receiver.as_ref(), &current_fold.call_values(&arguments)?)?;
            let unchanged = baseline_fold.at(
                receiver_baseline.as_ref().or(receiver.as_ref()),
                &baseline_fold.call_values(&arguments)?,
            )?;
            let call = operand.trim().to_string();
            Some(if changed == unchanged {
                CallReading::Agrees(call)
            } else {
                // Only a bare call's scalar is read as separating. A
                // receiver call, a path-qualified call (#20204), a record
                // argument (#14840) or a tuple that differs stays unread, so
                // the #15272 readings grant nothing.
                match (changed, &receiver) {
                    (Folded::Scalar(changed), None)
                        if !path_qualified
                            && !current_fold.has_record_parameters()
                            && !baseline_fold.has_record_parameters() =>
                    {
                        CallReading::Separates(call, changed)
                    }
                    _ => return None,
                }
            })
        };
        read().unwrap_or(CallReading::Unread)
    };
    let mut inexact = None;
    let mut agreeing = None;
    let mut every_mention_agrees = true;
    for &test in tests {
        let mentions = count_name_tokens(test.body.as_str(), &owner.name);
        if mentions == 0 {
            continue;
        }
        if test_outcome_unread(test, owner, index) {
            every_mention_agrees = false;
            continue;
        }
        let unreached = unread_lines(test);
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
                        note(read_call(side, test.body.as_str(), &oracle.text), false);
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
                    let reading = read_call(&operand.text, test.body.as_str(), &oracle.text);
                    let reading = if asserts_inequality {
                        reading
                    } else {
                        reading.pinned_to(expected)
                    };
                    if let Some(call) = note(reading, !asserts_inequality)
                        && settles(test, oracle)
                    {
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
                    read_call(&condition, test.body.as_str(), &oracle.text)
                        .pinned_to(Some(Value::Bool(!negated))),
                    true,
                )
                && settles(test, oracle)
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
    index: Option<&RustIndex>,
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
        if case_row_bindings(test).is_some() || owner_name_rebinds_in_test(test, owner, index) {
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
    (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_'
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
    let mut operands = resolve_operands(operands, oracle_text, test_body);
    // #19988: read after the `let`s, so `let e = (0u32, 4);` compares its
    // tuple, and a table row's expected tuple stays a name.
    if let [left, right] = operands.as_mut_slice()
        && let Some((actual, expected)) =
            tuple_pair::deciding_element(&left.text, &right.text, true)
    {
        left.text = actual;
        right.text = expected;
    }
    operands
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
                    projection: Vec::new(),
                },
                None => ResolvedOperand {
                    text: operand,
                    binding: None,
                    projection: Vec::new(),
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
/// Smoke-only `unwrap()`/`expect()` fragments are indexed as oracles
/// (RIPR-SPEC-0227) but are not assertions the invisibility fold reads.
fn oracle_participates_in_invisibility(oracle_text: &str) -> bool {
    equality_assertion_shape(oracle_text).is_some()
        || boolean_assertion_call(oracle_text).is_some()
        || crate::analysis::classify::literal_matches_assertion_operands(oracle_text).is_some()
}

fn invisibility_operands(oracle_text: &str, test_body: &str) -> Vec<ResolvedOperand> {
    let operands = assertion_operands(oracle_text, test_body);
    if !operands.is_empty() {
        return operands;
    }
    crate::analysis::classify::literal_matches_assertion_operands(oracle_text)
        .map(|pair| resolve_operands(Vec::from(pair), oracle_text, test_body))
        .unwrap_or_default()
}

/// [`invisibility_operands`] for a literal tail (#20262): a field or index
/// projection is split off each operand, so `v.total` and `f(1, 2)[0]` resolve
/// to the call they read a part of, and a bare `assert!(v.big)` condition is
/// an operand too. An operand whose projection is not read stays as written,
/// which then holds no readable owner call.
fn projected_operands(oracle_text: &str, test_body: &str) -> Vec<ResolvedOperand> {
    let mut operands: Vec<String> = match equality_assertion_shape(oracle_text) {
        Some((_, arguments)) => arguments.into_iter().take(2).collect(),
        None => crate::analysis::classify::equality_condition_operands(oracle_text)
            .map(Vec::from)
            .unwrap_or_default(),
    };
    if operands.is_empty()
        && let Some((condition, _negated)) = boolean_assertion_call(oracle_text)
    {
        operands.push(condition);
    }
    if operands.is_empty() {
        return invisibility_operands(oracle_text, test_body);
    }
    operands
        .into_iter()
        .map(|operand| {
            let unread = || ResolvedOperand {
                text: operand.clone(),
                binding: None,
                projection: Vec::new(),
            };
            let Some((base, outer)) = split_projection(&operand) else {
                return unread();
            };
            let name = base.trim().to_string();
            let Some(initializer) = let_initializer(test_body, &name, oracle_text) else {
                return ResolvedOperand {
                    text: base,
                    binding: None,
                    projection: outer,
                };
            };
            // `let t = f(1, 2).total;` reads a part before the assertion does.
            let Some((text, mut projection)) = split_projection(&initializer) else {
                return unread();
            };
            projection.extend(outer);
            ResolvedOperand {
                text,
                binding: Some(name),
                projection,
            }
        })
        .collect()
}

/// Whether every binding read in part is named nowhere in `test_body` but in
/// its `let` and in the operands resolved through it. Another use (a second
/// check outside an assertion, a write to a field, a helper, an inline format
/// capture) may read the part that did change.
fn projected_bindings_are_only_asserted(
    test_body: &str,
    resolved: &[Vec<ResolvedOperand>],
) -> bool {
    let operands = || resolved.iter().flatten();
    operands()
        .filter(|operand| !operand.projection.is_empty())
        .filter_map(|operand| operand.binding.as_deref())
        .all(|name| {
            let reads = operands()
                .filter(|operand| operand.binding.as_deref() == Some(name))
                .count();
            code_name_tokens(test_body, name) == reads + 1 && !captured_in_format(test_body, name)
        })
}

/// Whether `text` spells `{name}` or `{name:..}`, the inline capture a format
/// string reads a binding by. The name count masks string contents, so it does
/// not see this read. Any such spelling counts, in an assertion message too.
fn captured_in_format(text: &str, name: &str) -> bool {
    let open = format!("{{{name}");
    text.match_indices(&open).any(|(start, _)| {
        text[start + open.len()..]
            .trim_start()
            .starts_with(['}', ':'])
    })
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
/// #17347: any other shared one-argument call (`level(n)` to
/// `level(n.min(4))`) is peeled the same way under its parameters' shared
/// integer type; see [`call_wrapper_peel`].
fn shared_constructor_payloads(current: &str, baseline: &str) -> Option<(String, String)> {
    let constructor_peel = || {
        let (current_constructor, current_payload) = constructor_payload_function(current, false)?;
        let (baseline_constructor, baseline_payload) =
            constructor_payload_function(baseline, false)?;
        (current_constructor == baseline_constructor).then_some((current_payload, baseline_payload))
    };
    constructor_peel()
        .or_else(|| call_wrapper_peel::shared_call_wrapper_payloads(current, baseline))
}

/// The one declared integer width every parameter of a rebuilt `-> bool`
/// payload function shares, which its intermediates must fit (#16400). A
/// non-`bool` return, no parameter, a parameter of no recognized integer
/// width, or parameters of two widths is `None`: no single width then bounds
/// the arithmetic, and the peeled boolean stays unread.
fn bool_payload_operand_range(function_text: &str) -> Option<(i128, i128)> {
    let parse = parse_clean_source_file_memoized(function_text)?;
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
/// see [`shared_constructor_payloads`]. `method` admits a `self` parameter,
/// which the rewrite keeps; only [`item_receiver_change`] reads one.
fn constructor_payload_function(body: &str, method: bool) -> Option<(String, String)> {
    let parse = parse_clean_source_file_memoized(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    if function.generic_param_list().is_some() {
        return None;
    }
    let param_list = function.param_list()?;
    if param_list.self_param().is_some() && !method {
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
    /// The fields and indices the assertion reads of `text`'s value (#20262);
    /// only [`projected_operands`] sets it.
    projection: Vec<Step>,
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
/// When `operand` is `name.suffix` and `name` has one initializer, the fold
/// reads `initializer.suffix` (#22396). A `mut` binding stays a name: a call
/// between the two (`v.grow()`) may have changed what it holds.
fn let_bound_method_operand(operand: &str, test_body: &str, oracle_text: &str) -> String {
    let trimmed = operand.trim();
    let initializer = trimmed.find('.').and_then(|dot| {
        let name = trimmed[..dot].trim();
        if !is_local_name(name) || binds_mutably(test_body, name) {
            return None;
        }
        // Without one place for the assertion, a single `let` in the test
        // still binds the name.
        let anchor = single_occurrence(test_body, oracle_text.trim());
        let_initializer_at(test_body, name, anchor)
            .map(|initializer| (initializer, &trimmed[dot..]))
    });
    match initializer {
        Some((initializer, suffix)) if owner_fold::takes_a_suffix(&initializer) => {
            format!("{initializer}{suffix}")
        }
        // `let v = a + b;` beside `v.max(5)` is `(a + b).max(5)`.
        Some((initializer, suffix)) => format!("({initializer}){suffix}"),
        None => trimmed.to_string(),
    }
}

/// Whether a `let mut name` stands anywhere in `body`.
fn binds_mutably(body: &str, name: &str) -> bool {
    crate::analysis::value_resolution::let_keyword_offsets(body)
        .filter_map(|at| {
            let binding = body[at + "let".len()..].trim_start().strip_prefix("mut")?;
            let bound = binding.trim_start();
            (bound.len() < binding.len()).then(|| bound.strip_prefix(name))?
        })
        .any(|rest| !rest.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_'))
}

fn let_initializer(body: &str, name: &str, assertion: &str) -> Option<String> {
    // Most operands are calls or literals: finding the assertion reads the
    // whole body, so only a name asks for it.
    if !is_local_name(name) {
        return None;
    }
    let_initializer_at(body, name, single_occurrence(body, assertion.trim()))
}

/// Whether `text` can be the name of a local: a literal such as `10` is
/// spelled with the same characters, and nothing binds it.
fn is_local_name(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(|ch: char| ch.is_ascii_digit())
        && text
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
}

fn let_initializer_at(body: &str, name: &str, anchor: Option<usize>) -> Option<String> {
    if !is_local_name(name) {
        return None;
    }
    // A later `name = ..`, `name += ..` or `&mut name` changes the compared
    // value after the initializer, so the initializer alone is not it.
    let mutated = body.match_indices(name).any(|(at, _)| {
        let before = body[..at].chars().next_back();
        let after = body[at + name.len()..].trim_start();
        let whole = !before.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
            && !after.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_');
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
    // Braces inside comments, strings and char literals (`'{'`, `// }`) do
    // not open or close a block; the mask keeps byte offsets.
    let masked = anchor.map(|_| crate::analysis::mask_comments_and_strings(body));
    let mut found = None;
    let mut reaching = None;
    // With an anchor, a `let` inside a comment or string is not a binding
    // (`// let got = owner(2);`), so candidates come from the masked body;
    // the initializer text is still read from `body` at the same offsets.
    let scan = masked.as_deref().unwrap_or(body);
    for at in crate::analysis::value_resolution::let_keyword_offsets(scan) {
        let rest = body[at + "let".len()..].trim_start();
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

/// How many whole-identifier occurrences of `name` the code of `text` holds:
/// comment and string contents are erased first (#17956), and so is what
/// `stringify!` quotes, which never runs (#20189).
fn code_name_tokens(text: &str, name: &str) -> usize {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let quoted: usize = crate::analysis::extract::stringify_ranges(&masked)
        .into_iter()
        .filter_map(|range| masked.get(range))
        .map(|tokens| count_name_tokens(tokens, name))
        .sum();
    count_name_tokens(&masked, name).saturating_sub(quoted)
}

/// How many whole-identifier occurrences of `name` the `text` holds.
fn count_name_tokens(text: &str, name: &str) -> usize {
    text.split(|character: char| !crate::analysis::is_name_letter(character) && character != '_')
        .filter(|token| *token == name)
        .count()
}

/// Bounded witness inputs for a unary primitive integer owner. A divisor or
/// a saturation can hide a change below the small ones.
pub(in crate::analysis) const SEPARATION_WIDE_GRID: [i128; 16] = [
    0, 1, 2, 3, 5, 6, 7, 10, 16, 31, 64, 100, 255, 1000, 4096, 65536,
];

/// Whether `current` and `baseline` fold to different values at some call
/// over a grid of integer arguments: every parameter takes each value of the
/// [`separation_grid`], fixed values and the ones either version spells. More
/// than [`SEPARATION_MAX_PARAMETERS`] parameters are not searched.
fn versions_differ_on_small_inputs(current: &OwnerFold, baseline: &OwnerFold) -> bool {
    versions_differ_from(current, baseline, i128::MIN)
}

/// [`versions_differ_on_small_inputs`] at arguments of `least` and more.
fn versions_differ_from(current: &OwnerFold, baseline: &OwnerFold, least: i128) -> bool {
    versions_differ_on_grid(current, baseline, None, least)
}

/// [`versions_differ_from`] for a tail below `guards`: it can witness a
/// difference only where every guard is known to fall through. No witness
/// leaves the earlier reading intact.
fn versions_differ_on_grid(
    current: &OwnerFold,
    baseline: &OwnerFold,
    guards: Option<&guarded_tail::Guards>,
    least: i128,
) -> bool {
    const SEPARATION_MAX_PARAMETERS: usize = 4;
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
    // #14840: a record parameter's fields are inputs too, flattened the
    // same way in both versions or not compared at all.
    let parameters = fields.len() + current.flat_parameters();
    if parameters == 0
        || parameters > SEPARATION_MAX_PARAMETERS
        || has_receiver != baseline.has_receiver()
        || !current.same_record_layout(baseline)
    {
        return false;
    }
    let mut grid = separation_grid::separation_grid(
        parameters,
        current,
        baseline,
        guards.map(|g| g.exits.as_str()),
    );
    grid.retain(|value| *value >= least);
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
        if guards.is_none_or(|guards| guards.reaches_tail(own_arguments)) {
            let (changed, changed_overflows) =
                observe_operand_overflow(|| current.at(receiver.as_ref(), own_arguments));
            let (unchanged, unchanged_overflows) =
                observe_operand_overflow(|| baseline.at(receiver.as_ref(), own_arguments));
            match (changed, unchanged) {
                (Some(changed), Some(unchanged)) if changed != unchanged => return true,
                // #17022: one version's comparison operand overflows its own
                // integer type at this input (a debug panic, a release wrap)
                // while the other returns a value, so the versions differ here.
                (Some(_), None) if unchanged_overflows => return true,
                (None, Some(_)) if changed_overflows => return true,
                _ => {}
            }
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
pub(super) fn contradiction_summary(expected: &str, evaluated: &str) -> String {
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
        || file_shadow::test_file_shadows_owner_name(test, owner, index)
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
fn owner_name_rebinds_in_test(
    test: &TestSummary,
    owner: &FunctionSummary,
    index: Option<&RustIndex>,
) -> bool {
    test.let_bindings
        .iter()
        .any(|binding| binding.name == owner.name)
        || body_declares_same_name_fn(test, &owner.name)
        || body_imports_same_name(test, &owner.name)
        || index.is_some_and(|index| file_shadow::test_file_shadows_owner_name(test, owner, index))
}

fn body_declares_same_name_fn(test: &TestSummary, owner_name: &str) -> bool {
    same_name_items(&test.body, owner_name).declares_fn
}

/// Whether the test body holds a `use` item naming `owner_name`
/// (`use crate::rival::f;` in a nested block) or a glob import: the bare
/// call may then name the imported function, not the owner.
fn body_imports_same_name(test: &TestSummary, owner_name: &str) -> bool {
    same_name_items(&test.body, owner_name).rebinds
}

/// What a test body's own items and patterns do with one owner name.
#[derive(Clone, Copy)]
struct SameNameItems {
    /// A nested `fn` declares the name.
    declares_fn: bool,
    /// An import, constant, static or pattern may bind the name.
    rebinds: bool,
}

thread_local! {
    static SAME_NAME_ITEMS: BodyMemo<SameNameItems> = const { BodyMemo::new() };
}

fn same_name_items(body: &str, owner_name: &str) -> SameNameItems {
    SAME_NAME_ITEMS
        .with(|memo| memo.get_or_read(body, owner_name, || walk_same_name_items(body, owner_name)))
}

fn walk_same_name_items(body: &str, owner_name: &str) -> SameNameItems {
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file_memoized(body) else {
        return SameNameItems {
            declares_fn: false,
            // An unparsed body cannot show that no import rebinds the name.
            rebinds: true,
        };
    };
    let names_owner = |name: Option<ast::Name>| name.is_some_and(|name| name.text() == owner_name);
    let mut items = SameNameItems {
        declares_fn: false,
        rebinds: false,
    };
    for node in parse.tree().syntax().descendants() {
        if let Some(item) = ast::Fn::cast(node.clone()) {
            items.declares_fn |= names_owner(item.name());
        } else if let Some(item) = ast::Use::cast(node.clone()) {
            let text = item.syntax().text().to_string();
            // A glob (`use crate::rival::*;`) may bring in the name too.
            items.rebinds |= text.contains('*') || count_name_tokens(&text, owner_name) > 0;
        // Any other local binding of the name (`const f: fn(u32) -> u32 =
        // ..`, a `static`, a closure parameter or a pattern) makes a later
        // `f(..)` call something the fold does not evaluate.
        } else if let Some(item) = ast::Const::cast(node.clone()) {
            items.rebinds |= names_owner(item.name());
        } else if let Some(item) = ast::Static::cast(node.clone()) {
            items.rebinds |= names_owner(item.name());
        } else if let Some(pat) = ast::IdentPat::cast(node) {
            items.rebinds |= names_owner(pat.name());
        }
    }
    items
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
    let mut arguments = equality_assertion_arguments(oracle_text)?;
    // #19988: a tuple compared with a tuple is decided by its one open
    // element, so every reader of this shape sees that pair.
    if let [left, right, ..] = arguments.as_mut_slice()
        && let Some((actual, expected)) = tuple_pair::deciding_element(left, right, false)
    {
        *left = actual;
        *right = expected;
    }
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
    let masked = crate::analysis::extract::mask_comments_and_strings(trimmed);
    let inside = super::delimited_range(&masked, open)?;
    // The call must consume the whole operand: `owner(1).abs()` or
    // `owner(1) + 1` asserts a value the fold of `owner(1)` never computed,
    // so a trailing expression leaves the pair not evaluable instead of
    // contradicting against a transformed result.
    if inside.end + 1 != trimmed.len() {
        return None;
    }
    Some(super::split_top_level_commas(&trimmed[inside]))
}

/// The arguments of the one owner call `operand` spells, bare, wrapped or
/// path-qualified, as the invisibility fold reads it.
fn invisible_call_arguments(operand: &str, owner_name: &str) -> Option<Vec<String>> {
    owner_call_arguments(operand, owner_name)
        .or_else(|| wrapped_owner_call_arguments(operand, owner_name))
        .or_else(|| qualified_owner_call_arguments(operand, owner_name))
        .or_else(|| unwrapped_owner_call_arguments(operand, owner_name))
}

/// #20377: the owner call's arguments when `operand` is `owner(..).unwrap()`
/// or `owner(..).expect("..")`. The unwrapped value is the call's `Some` /
/// `Ok` payload, so two versions that return the same value at the call also
/// unwrap to the same value. Invisibility only, as
/// [`qualified_owner_call_arguments`]: reading the call through the unwrap can
/// only withhold credit.
fn unwrapped_owner_call_arguments(operand: &str, owner_name: &str) -> Option<Vec<String>> {
    let operand = operand.trim();
    let call = operand.strip_suffix(".unwrap()").or_else(|| {
        let (call, message) = operand.strip_suffix(')')?.rsplit_once(".expect(")?;
        let message = message.trim();
        (message.len() >= 2 && message.starts_with('"') && message.ends_with('"')).then_some(call)
    })?;
    owner_call_arguments(call, owner_name)
        .or_else(|| qualified_owner_call_arguments(call, owner_name))
}

/// #19069: the value one version of the owner returns at the call `operand`
/// spells, where an argument that is itself an owner call (`owner(owner(0))`)
/// folds first through the same version and enters as its integer value.
/// Anything the fold cannot complete is `None`, which keeps the caller's
/// reading. Receiver-less owners only: the callers gate on that.
fn fold_nested_owner_call(operand: &str, owner_name: &str, fold: &OwnerFold) -> Option<Folded> {
    let outer_path = call_path_prefix(operand, owner_name)?;
    fold_owner_call_arguments(
        invisible_call_arguments(operand, owner_name)?,
        owner_name,
        &outer_path,
        fold,
    )
}

fn fold_owner_call_arguments(
    mut arguments: Vec<String>,
    owner_name: &str,
    outer_path: &str,
    fold: &OwnerFold,
) -> Option<Folded> {
    for argument in &mut arguments {
        if let NestedArgument::Call(inner) = nested_argument(argument, owner_name, outer_path)? {
            if !fold.has_fixed_width_integer_signature() {
                return None;
            }
            match fold_owner_call_arguments(inner, owner_name, outer_path, fold)? {
                Folded::Scalar(Value::Int(value)) => *argument = value.to_string(),
                _ => return None,
            }
        }
    }
    let values = fold.call_values(&arguments)?;
    fold.at(None, &values)
}

/// #19069: how many owner-name tokens sit in top-level statements of `test`
/// whose value is discarded for certain: `let _ = owner(lits);`, a `let _name =
/// owner(lits);` whose name is never mentioned again, or the expression
/// statement `owner(lits);`. Each must be exactly one owner call at literal
/// arguments that both versions fold to a scalar there (an overflow or an
/// unread shape is a possible panic on one version, and is not counted).
fn discarded_owner_call_mentions(
    test: &TestSummary,
    owner_name: &str,
    current: &OwnerFold,
    baseline: &OwnerFold,
) -> usize {
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file_memoized(test.body.as_str())
    else {
        return 0;
    };
    let Some(statements) = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
        .and_then(|function| function.body())
        .and_then(|body| body.stmt_list())
    else {
        return 0;
    };
    let completes = |call: &str| {
        count_name_tokens(call, owner_name) == 1
            && current.has_fixed_width_integer_signature()
            && baseline.has_fixed_width_integer_signature()
            && owner_call_arguments(call, owner_name)
                .or_else(|| qualified_owner_call_arguments(call, owner_name))
                .is_some_and(|arguments| {
                    let scalar = |fold: &OwnerFold| {
                        fold.call_values(&arguments)
                            .and_then(|values| fold.at(None, &values))
                            .is_some_and(|folded| matches!(folded, Folded::Scalar(_)))
                    };
                    scalar(current) && scalar(baseline)
                })
    };
    statements
        .statements()
        .filter_map(|statement| match statement {
            ast::Stmt::LetStmt(binding) => {
                let discarded = match binding.pat()? {
                    ast::Pat::WildcardPat(_) => true,
                    ast::Pat::IdentPat(ident) => {
                        let name = ident.name()?.text().to_string();
                        ident.pat().is_none()
                            && ident.ref_token().is_none()
                            && name.len() > 1
                            && name.starts_with('_')
                            && count_name_tokens(test.body.as_str(), &name) == 1
                    }
                    _ => false,
                };
                if !discarded || binding.let_else().is_some() {
                    return None;
                }
                let initializer = binding.initializer()?;
                completes(&initializer.syntax().text().to_string()).then_some(1)
            }
            ast::Stmt::ExprStmt(expression) => {
                let call = ast::CallExpr::cast(expression.expr()?.syntax().clone())?;
                completes(&call.syntax().text().to_string()).then_some(1)
            }
            _ => None,
        })
        .sum()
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
    let name_end = trimmed.find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))?;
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
                .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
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
/// exact-arithmetic answer (#16400). The token fold checks integer literals
/// against the same range. Range-shaped tails use their own evaluator.
fn fold_function_value_within(
    body: &str,
    arguments: &[i128],
    operand_range: Option<(i128, i128)>,
) -> Option<Value> {
    fold_function_value_with_helpers(body, arguments, operand_range, None)
}

/// [`fold_function_value_within`] that also evaluates a call to one of
/// `helpers` (#18353); `None` stops at every call, as before.
fn fold_function_value_with_helpers(
    body: &str,
    arguments: &[i128],
    operand_range: Option<(i128, i128)>,
    helpers: Option<&FoldHelpers>,
) -> Option<Value> {
    let plan = run_memo::memoize(Product::OwnerFoldPlan, 0, body, || {
        Rc::new(FoldPlan::read(body))
    });
    plan.as_ref().as_ref()?.fold(
        arguments,
        operand_range,
        helpers.filter(|helpers| !helpers.is_empty()),
    )
}

/// The argument-independent reading of one function text for the fold.
struct FoldPlan {
    names: Vec<String>,
    widths: BTreeMap<String, (i128, i128)>,
    fold_range: Option<(i128, i128)>,
    /// #19793: the immutable `let`s before the returned expression, as
    /// (name, initializer), evaluated in order once the parameters are bound.
    lets: Vec<(String, String)>,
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
        let parse = parse_clean_source_file_memoized(body)?;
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
        let mut widths = BTreeMap::new();
        for param in param_list.params() {
            let ast::Pat::IdentPat(ident) = param.pat()? else {
                return None;
            };
            // A subpattern (`x @ (a, b)`) does not bind the written name alone.
            if ident.pat().is_some() {
                return None;
            }
            let name = ident.name()?.text().to_string();
            // A declared-width parameter bounds the inputs the real function
            // accepts; an argument outside it names a call that cannot compile.
            let width = param
                .ty()
                .and_then(|ty| declared_integer_range(&ty.syntax().text().to_string()));
            if let Some(width) = width {
                widths.insert(name.clone(), width);
            }
            names.push(name);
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
        let (lets, block) =
            read_let_prefix(&block, &names, fold_range).unwrap_or_else(|| (Vec::new(), block));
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
                let tokens = tokenize(&masked)?;
                if !admits_width_sensitive_reads(&tokens, fold_range) {
                    return None;
                }
                FoldPlanBlock::Tokens(tokens)
            }
        };
        Some(Self {
            names,
            widths,
            fold_range,
            lets,
            block,
            suffixed_literal,
        })
    }

    fn fold(
        &self,
        arguments: &[i128],
        operand_range: Option<(i128, i128)>,
        helpers: Option<&FoldHelpers>,
    ) -> Option<Value> {
        if self.names.len() != arguments.len() {
            return None;
        }
        for (name, value) in self.names.iter().zip(arguments.iter().copied()) {
            if let Some((low, high)) = self.widths.get(name)
                && !(*low..=*high).contains(&value)
            {
                return None;
            }
        }
        let mut environment: BTreeMap<String, i128> = self
            .names
            .iter()
            .cloned()
            .zip(arguments.iter().copied())
            .collect();
        for (name, initializer) in &self.lets {
            let value = fold_expression_with_width(initializer, &environment, self.fold_range)?;
            environment.insert(name.clone(), value);
        }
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
            FoldPlanBlock::Tail(tail) => tail.fold(&environment, self.fold_range, &self.widths),
            FoldPlanBlock::Tokens(tokens) => {
                let uniform = self.fold_range.filter(|range| {
                    self.names
                        .iter()
                        .all(|name| self.widths.get(name) == Some(range))
                });
                // Per-parameter widths in declaration order; `None` marks a
                // parameter with no declared integer width.
                let parameter_widths: Vec<Option<(i128, i128)>> = self
                    .names
                    .iter()
                    .map(|name| self.widths.get(name).copied())
                    .collect();
                // A cast, a helper call (#18353) or a `let` (#19793) can give an
                // operand a type no parameter has.
                let has_other_type = !self.lets.is_empty()
                    || tokens.iter().any(|token| {
                        matches!(token, Token::Ident(name) if name == "as"
                        || helpers.is_some_and(|helpers| helpers.body(name).is_some()))
                    });
                let operand_width =
                    comparison_operand_width(range, uniform, &parameter_widths, has_other_type);
                fold_block_with_helpers(
                    tokens,
                    &environment,
                    range,
                    uniform,
                    &self.widths,
                    operand_width,
                    helpers,
                )
            }
        }
    }
}

mod arm_value;
pub(in crate::analysis) use arm_value::ReturnedValueChange;
mod variant_exit;
pub(in crate::analysis) use variant_exit::SoleVariantExit;
mod branch_index;
mod branch_line;
mod byte_literal;
mod call_wrapper_peel;
mod changed_condition;
mod char_literal;
pub(in crate::analysis) use changed_condition::{
    UnseenCondition, call_that_separates_the_edit, condition_agrees_at_every_call,
    condition_edit_separates_at,
};
mod composite_tail;
mod const_argument;
mod constructor_receiver;
mod enum_cast_receiver;
mod evaluated_std_call;
mod file_shadow;
#[cfg(test)]
mod file_shadow_tests;
mod guarded_tail;
mod helper_call;
mod item_receiver_change;
pub(in crate::analysis) use constructor_receiver::ReceiverConstructors;
pub(in crate::analysis) use enum_cast_receiver::ReceiverDiscriminants;
pub(in crate::analysis) use evaluated_std_call::{
    flagged_change_is_invisible, std_call_change_is_invisible,
};
pub(in crate::analysis) use helper_call::FoldHelpers;
mod let_bound_argument;
pub(in crate::analysis) use let_bound_argument::with_let_bound_values;
mod literal_range_input;
pub(in crate::analysis) use literal_range_input::{
    literal_range_call_may_pin, literal_range_operands_vary,
};
mod module_const_inline;
mod neutral_operand;
mod operand_change;
mod owner_fold;
mod recursive_owner;
mod row_argument;
mod separation_grid;
mod transformed_call;
mod tuple_guard;
mod tuple_pair;
mod zero_factor;
pub(in crate::analysis) use branch_line::skipped_branch_change;
use composite_tail::{CompositeTail, Step, split_projection};
pub(in crate::analysis) use neutral_operand::NeutralStateOperand;
pub(in crate::analysis) use operand_change::{
    OperandFiles, asserted_operand_hides_change, rebinds_a_read_name,
};
use owner_fold::{Folded, OwnerFold, receiver_call};
pub(in crate::analysis) use tuple_guard::tuple_branch_reached;
pub(in crate::analysis) use zero_factor::every_call_zeroes_a_factor_of_the_product;

#[cfg(test)]
mod fold_plan;

thread_local! {
    /// Set when a fold on this thread refuses a comparison because an
    /// operand's arithmetic left its declared integer widths (#17022). Read
    /// only through [`observe_operand_overflow`].
    static OPERAND_OVERFLOW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `fold` and report whether it refused at a comparison whose operand
/// arithmetic overflowed every integer type the operand can have
/// ([`Parser::operands_certainly_overflow`]). Such a refusal is a real
/// overflow of the owner at that input, not a shape the fold cannot read or
/// a value that only the conservative operand bound refuses.
fn observe_operand_overflow<T>(fold: impl FnOnce() -> Option<T>) -> (Option<T>, bool) {
    OPERAND_OVERFLOW.with(|flag| flag.set(false));
    let value = fold();
    let overflowed = value.is_none() && OPERAND_OVERFLOW.with(std::cell::Cell::get);
    OPERAND_OVERFLOW.with(|flag| flag.set(false));
    (value, overflowed)
}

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

/// One literal-only range count with both endpoints replaced by their primitive
/// values. Preserve the rest of the function byte for byte: a changed cast,
/// range operator, attribute or other expression can change the result.
struct LiteralCount {
    source: String,
    width: (i128, i128),
    wrapped: bool,
}

impl LiteralCount {
    fn read(body: &str) -> Option<Self> {
        let parse = parse_clean_source_file_memoized(body)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let block = function.body()?;
        let RangeTail::Reduction {
            range,
            reduction: Reduction::Count,
            ..
        } = RangeTail::of_block(&block)?
        else {
            return None;
        };
        // An empty environment rejects named endpoints. A final cast constrains
        // the count's return value, never the integers that form the range.
        let width @ (low, high) = range.count_element_width(&BTreeMap::new())?;
        let modulus = high - low + 1;
        let expr = block.stmt_list()?.tail_expr()?;
        let range = expr.syntax().descendants().find_map(ast::RangeExpr::cast)?;
        let mut source = body.to_owned();
        let mut wrapped = false;
        // Replace from right to left so both source offsets remain valid.
        for endpoint in [range.end()?, range.start()?] {
            let ast::Expr::Literal(literal) = &endpoint else {
                return None;
            };
            let ast::LiteralKind::IntNumber(number) = literal.kind() else {
                return None;
            };
            if number
                .suffix()
                .is_some_and(|suffix| !INTEGER_SUFFIXES.contains(&suffix))
            {
                return None;
            }
            let written = number.value().ok()?;
            let residue = i128::try_from(written % u128::try_from(modulus).ok()?).ok()?;
            let converted = if residue > high {
                residue - modulus
            } else {
                residue
            };
            wrapped |= u128::try_from(converted).ok() != Some(written);
            source.replace_range(
                std::ops::Range::<usize>::from(endpoint.syntax().text_range()),
                &converted.to_string(),
            );
        }
        Some(Self {
            source,
            width,
            wrapped,
        })
    }
}

/// #18534: two spellings of the same literal count are equal for every call.
/// Unlike the general assertion fold this proves no exact runtime return value
/// and needs no hypothetical separating input. The caller establishes the
/// base-side owner and the availability of the ordinary integer prelude.
pub(in crate::analysis) fn same_wrapped_literal_count(current: &str, baseline: &str) -> bool {
    if ![current, baseline]
        .iter()
        .all(|s| s.contains("..") && s.contains("count"))
    {
        return false;
    }
    LiteralCount::read(current)
        .zip(LiteralCount::read(baseline))
        .is_some_and(|(new, old)| {
            (new.wrapped || old.wrapped) && new.width == old.width && new.source == old.source
        })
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
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
    let name = trimmed.starts_with(|ch: char| ch.is_alphabetic() || ch == '_')
        && trimmed
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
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

    /// A count returns `usize` independently of the range's element type.
    /// A named endpoint or an integer suffix fixes that type. With only
    /// unsuffixed literal endpoints Rust defaults the elements to `i32`.
    fn count_element_width(&self, widths: &BTreeMap<String, (i128, i128)>) -> Option<(i128, i128)> {
        let mut inferred = None;
        for endpoint in self.start.iter().chain(&self.end) {
            let text = endpoint.trim();
            let width = if text.starts_with(|c: char| c.is_alphabetic() || c == '_') {
                *widths.get(text)?
            } else if let Some(suffix) = INTEGER_SUFFIXES
                .iter()
                .find(|suffix| text.ends_with(**suffix))
            {
                declared_integer_range(suffix)?
            } else {
                continue;
            };
            if inferred
                .replace(width)
                .is_some_and(|previous| previous != width)
            {
                return None;
            }
        }
        inferred.or_else(|| declared_integer_range("i32"))
    }

    /// The half-open integer interval `[start, stop)` the range covers, with
    /// open sides as `None`.
    fn bounds(
        &self,
        environment: &BTreeMap<String, i128>,
        width: (i128, i128),
    ) -> Option<(Option<i128>, Option<i128>)> {
        let start = match &self.start {
            Some(text) => Some(range_operand(text, environment, width)?),
            None => None,
        };
        let stop = match &self.end {
            Some(text) => {
                let end = range_operand(text, environment, width)?;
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

    fn contains(
        &self,
        value: i128,
        environment: &BTreeMap<String, i128>,
        width: (i128, i128),
    ) -> Option<bool> {
        let (start, stop) = self.bounds(environment, width)?;
        Some(start.is_none_or(|start| start <= value) && stop.is_none_or(|stop| value < stop))
    }
}

/// Range operands are restricted to a literal (optionally negated) or one
/// parameter. Check the written value before converting an inclusive upper
/// bound to a half-open stop, which may legitimately be one past the maximum.
fn range_operand(
    text: &str,
    environment: &BTreeMap<String, i128>,
    width: (i128, i128),
) -> Option<i128> {
    let value = fold_expression(text, environment)?;
    (width.0..=width.1).contains(&value).then_some(value)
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
        widths: &BTreeMap<String, (i128, i128)>,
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
                // A sum or product accumulates in the owner's return type,
                // so its width must be known: an unresolved alias (`Byte`)
                // or a cast (whose source width is the inferred element
                // type) could wrap where the fold sees an unequal value.
                // `count()` accumulates in `usize`.
                let element_width = match reduction {
                    Reduction::Count => range.count_element_width(widths)?,
                    Reduction::Sum | Reduction::Product if cast.is_none() => fold_range?,
                    _ => return None,
                };
                let (Some(start), Some(stop)) = range.bounds(environment, element_width)? else {
                    return None;
                };
                let value = reduce(*reduction, start, stop)?;
                let value = within(value, *cast)?;
                within(value, fold_range).map(Value::Int)
            }
            Self::Contains { range, subject } => {
                let value = *environment.get(subject)?;
                range
                    .contains(value, environment, *widths.get(subject)?)
                    .map(Value::Bool)
            }
            Self::Match { subject, arms } => {
                let value = *environment.get(subject)?;
                let subject_width = *widths.get(subject)?;
                let result_width = fold_range?;
                let mut selected = None;
                for (patterns, result) in arms {
                    let mut hit = false;
                    for pattern in patterns {
                        hit |= match pattern {
                            ArmPattern::Wildcard => true,
                            ArmPattern::Literal(text) => {
                                range_operand(text, environment, subject_width)? == value
                            }
                            ArmPattern::Range(range) => {
                                range.contains(value, environment, subject_width)?
                            }
                        };
                    }
                    let result = range_operand(result, environment, result_width)?;
                    if hit {
                        selected.get_or_insert(result);
                    }
                }
                selected.map(Value::Int)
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

/// #14840: whether a block holding a cast or a record field read may be
/// folded. Either is read only when the block is one tail expression of
/// names, integer literals, casts, parentheses, unary minus and `+ - * / %`
/// under a recognized return width. Rust converts no integer implicitly, so
/// every arithmetic result there outside a cast operand has the return type,
/// and checking it against the return width is exact. Anywhere else (a
/// condition, a comparison, a method argument) an intermediate may have a
/// narrower type than the fold checks: a field's declared type is not seen,
/// and a parameter beside a cast may differ from the return type. A block
/// with neither keeps every reading it had.
fn admits_width_sensitive_reads(tokens: &[Token], fold_range: Option<(i128, i128)>) -> bool {
    let sensitive = tokens.iter().any(|token| {
        matches!(token, Token::Ident(name)
            if name == "as" || name.starts_with(owner_fold::RECORD_PARAMETER_PREFIX))
    });
    if !sensitive {
        return true;
    }
    let [Token::Symbol("{"), inner @ .., Token::Symbol("}")] = tokens else {
        return false;
    };
    fold_range.is_some()
        && inner.iter().all(|token| match token {
            Token::Int(_) => true,
            Token::Ident(name) => !matches!(
                name.as_str(),
                "if" | "else"
                    | "let"
                    | "return"
                    | "match"
                    | "loop"
                    | "while"
                    | "for"
                    | "true"
                    | "false"
                    | "break"
                    | "continue"
                    | "unsafe"
            ),
            Token::Symbol(symbol) => matches!(*symbol, "+" | "-" | "*" | "/" | "%" | "(" | ")"),
        })
}

/// `value` reduced into `low..=high` modulo the range's size: the two's
/// complement truncation an integer `as` cast performs. Every recognized
/// range is at most 64 bits wide, so the arithmetic cannot overflow.
fn wrap_to_width(value: i128, low: i128, high: i128) -> i128 {
    let size = high - low + 1;
    (value - low).rem_euclid(size) + low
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
            while end < bytes.len()
                && ((bytes[end].is_ascii_alphanumeric() || !bytes[end].is_ascii())
                    || bytes[end] == b'_')
            {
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
            if index < bytes.len()
                && ((bytes[index].is_ascii_alphabetic() || !bytes[index].is_ascii())
                    || bytes[index] == b'_')
            {
                let suffix_start = index;
                while index < bytes.len()
                    && ((bytes[index].is_ascii_alphanumeric() || !bytes[index].is_ascii())
                        || bytes[index] == b'_')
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
        if (byte.is_ascii_alphabetic() || !byte.is_ascii()) || byte == b'_' {
            let start = index;
            while index < bytes.len()
                && ((bytes[index].is_ascii_alphanumeric() || !bytes[index].is_ascii())
                    || bytes[index] == b'_')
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

type TailReachFold<'fold> =
    dyn Fn(&str, &BTreeMap<String, i128>, &BTreeMap<String, bool>) -> Option<Value> + 'fold;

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
    /// The width an integer literal must fit (#16481): the declared width
    /// [`Self::range`] already holds results to. An unsuffixed literal is
    /// `i32` unless inference ties it to a narrower type, and only a declared
    /// return width or operand width can name that tie. The typed statement
    /// fold of [`tail_reach`] passes none: its range is the narrowest width
    /// the owner spells anywhere, which a legal `i32` literal exceeds.
    literal_range: Option<(i128, i128)>,
    /// The shared declared range when every parameter and the return type
    /// are the same recognized integer type. The shifts and the saturating
    /// methods depend on the operand's own width, which the return range
    /// stands for only then: a comparison or a differently typed parameter
    /// can hold a value of another width.
    uniform: Option<(i128, i128)>,
    /// #14840: each owner parameter's declared integer width, read only to
    /// evaluate an `as` cast of that parameter. `None` outside an owner
    /// fold, where no cast is evaluated.
    widths: Option<&'a BTreeMap<String, (i128, i128)>>,
    /// #18353: the helper functions a bare call may evaluate; `None` (every
    /// fold but the invisibility reading's) leaves any call unevaluated.
    helpers: Option<&'a FoldHelpers>,
    /// #17022: the widths arithmetic inside a comparison operand may compute
    /// in. Rust evaluates `a + 250 > 5` in `a`'s own type, which can be
    /// narrower than the return width [`Self::range`] holds results to.
    operand_width: OperandWidth,
    /// The lowest and highest arithmetic result checked since the innermost
    /// enclosing comparison began reading its operands.
    operand_span: Option<(i128, i128)>,
    /// Whether the current comparison's operands read an owner parameter
    /// directly (#18728). Only such an operand has a parameter's type;
    /// literal-only arithmetic computes in `i32` whatever the parameters'
    /// widths, so its span says nothing about a parameter overflowing.
    operand_reads_parameter: bool,
}

/// The widths a comparison operand's arithmetic may compute in (#17022).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OperandWidth {
    /// The result range already bounds every operand: the owner's
    /// parameters and return type are one integer type, or the fold reads
    /// no owner parameters.
    Result,
    /// Every operand type the owner can name fits inside `low..=high`: the
    /// intersection of the result range, each parameter's declared width
    /// and `i32` (an unconstrained literal's type). `certain` is the hull of
    /// the parameters' declared widths when the body has no `as` cast and
    /// calls no folded helper (whose result has the return type): an
    /// operand that reads a parameter then has one parameter's type, so a
    /// result outside the hull overflows whichever type it has. Literal-only
    /// arithmetic computes in `i32` instead and is never read against the
    /// hull (#18728).
    Within {
        low: i128,
        high: i128,
        certain: Option<(i128, i128)>,
    },
    /// A parameter has no recognized integer width (an alias, a generic or
    /// a receiver field), so an operand's type is not known and any
    /// arithmetic inside a comparison leaves the fold unevaluated.
    Unknown,
}

/// [`OperandWidth`] for an owner whose result is held to `range`, whose
/// parameters and return type share `uniform` when they are one integer
/// type, and whose parameters declare `widths` in order. `has_other_type`
/// says that the body spells an `as` cast or calls a folded helper, whose
/// result need not have any parameter's type.
fn comparison_operand_width(
    range: Option<(i128, i128)>,
    uniform: Option<(i128, i128)>,
    widths: &[Option<(i128, i128)>],
    has_other_type: bool,
) -> OperandWidth {
    if uniform.is_some() {
        return OperandWidth::Result;
    }
    // Every recognized integer range holds zero, so the intersection is
    // never empty.
    let mut low = i128::from(i32::MIN);
    let mut high = i128::from(i32::MAX);
    // No result range: only the parameters and `i32` bound the operands.
    if let Some((width_low, width_high)) = range {
        low = low.max(width_low);
        high = high.min(width_high);
    }
    for width in widths {
        let Some((width_low, width_high)) = *width else {
            return OperandWidth::Unknown;
        };
        low = low.max(width_low);
        high = high.min(width_high);
    }
    let certain = (!has_other_type)
        .then(|| {
            widths
                .iter()
                .copied()
                .flatten()
                .reduce(|(low, high), (other_low, other_high)| {
                    (low.min(other_low), high.max(other_high))
                })
        })
        .flatten();
    OperandWidth::Within { low, high, certain }
}

impl<'a> Parser<'a> {
    /// The bit width of the uniform integer type, when there is one.
    fn uniform_bits(&self) -> Option<u32> {
        let (low, high) = self.uniform?;
        let magnitude = 128 - u128::try_from(high).ok()?.leading_zeros();
        Some(if low < 0 { magnitude + 1 } else { magnitude })
    }

    fn check_range(&mut self, value: i128) -> Option<i128> {
        match self.range {
            Some((low, high)) if !(low..=high).contains(&value) => None,
            _ => {
                self.operand_span = Some(match self.operand_span {
                    Some((low, high)) => (low.min(value), high.max(value)),
                    None => (value, value),
                });
                Some(value)
            }
        }
    }

    /// Whether an arithmetic result read for the current comparison's
    /// operands lies outside every type the operand can have
    /// ([`OperandWidth::Within`]'s `certain` hull), so the owner really
    /// overflows there.
    fn operands_certainly_overflow(&self) -> bool {
        let (
            Some((low, high)),
            OperandWidth::Within {
                certain: Some((certain_low, certain_high)),
                ..
            },
        ) = (self.operand_span, self.operand_width)
        else {
            return false;
        };
        self.operand_reads_parameter && (low < certain_low || certain_high < high)
    }

    /// Whether every arithmetic result read for the current comparison's
    /// operands fits [`Self::operand_width`] (#17022).
    fn operands_fit_their_width(&self) -> bool {
        let Some((low, high)) = self.operand_span else {
            return true;
        };
        match self.operand_width {
            OperandWidth::Result => true,
            OperandWidth::Within {
                low: width_low,
                high: width_high,
                ..
            } => width_low <= low && high <= width_high,
            OperandWidth::Unknown => false,
        }
    }

    /// [`Self::check_range`] for an integer token, against the width a
    /// literal can be tied to; see [`Self::literal_range`].
    fn check_literal(&self, value: i128) -> Option<i128> {
        match self.literal_range {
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

    /// A comparison computes its operands in their own type, not the
    /// owner's return type, so the arithmetic results read for them are
    /// also held to [`Self::operand_width`] (#17022). They still count
    /// toward any enclosing comparison's operands.
    fn parse_comparison(&mut self) -> Option<Value> {
        let enclosing = self.operand_span.take();
        // A parameter read inside a comparison types only that comparison's
        // operands; the enclosing operand gets a `bool`. Without an operator
        // (a parenthesized operand such as `(a + 291) > 5`) the read stays
        // with the enclosing operand.
        let enclosing_reads = std::mem::replace(&mut self.operand_reads_parameter, false);
        let mut compared = false;
        let value = self.parse_comparison_operands(&mut compared);
        self.operand_reads_parameter =
            enclosing_reads || (!compared && self.operand_reads_parameter);
        self.operand_span = match (enclosing, self.operand_span) {
            (Some((low, high)), Some((inner_low, inner_high))) => {
                Some((low.min(inner_low), high.max(inner_high)))
            }
            (enclosing, inner) => enclosing.or(inner),
        };
        value
    }

    fn parse_comparison_operands(&mut self, compared: &mut bool) -> Option<Value> {
        let left = self.parse_bit_or()?;
        let Some(op) = self.peek_symbol() else {
            return Some(left);
        };
        if !matches!(op, "==" | "!=" | "<" | "<=" | ">" | ">=") {
            return Some(left);
        }
        *compared = true;
        self.position += 1;
        let right = self.parse_bit_or()?;
        if !self.operands_fit_their_width() {
            if self.operands_certainly_overflow() {
                OPERAND_OVERFLOW.with(|flag| flag.set(true));
            }
            return None;
        }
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
        let mut left = self.parse_cast()?;
        loop {
            let op = match self.peek_symbol() {
                Some("*") => "*",
                Some("/") => "/",
                Some("%") => "%",
                _ => return Some(left),
            };
            self.position += 1;
            let right = self.parse_cast()?;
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

    /// #14840: a unary operand, optionally cast `as` a recognized integer
    /// type (`-a as i64`, `a as u16 as u8`). `as` binds tighter than `*` and
    /// looser than unary `-`. A cast is evaluated only where its operand's
    /// own type is known exactly: a parameter of declared width, that
    /// parameter negated, an earlier cast in the same chain, or a
    /// parenthesized group of same-width parameters and literals
    /// ([`Self::cast_operand_group`], #17347), whose intermediates are held
    /// to that width. Any other operand (a literal, whose type is inferred;
    /// any other parenthesized expression, whose intermediates may overflow a
    /// narrower type than the fold checks) leaves the fold unevaluated. The chain's last target must
    /// be the return width every later result is checked against, so
    /// arithmetic on the cast value is held to its own type (see
    /// [`admits_width_sensitive_reads`]). The cast wraps
    /// to the target's width as Rust's integer `as` does.
    fn parse_cast(&mut self) -> Option<Value> {
        // The operand is read at its own declared width before any result
        // width applies: `-a as u8` negates in `a`'s type.
        if let Some(widths) = self.widths {
            let (negated, name_at) = match self.tokens.get(self.position) {
                Some(Token::Symbol("-")) => (true, self.position + 1),
                _ => (false, self.position),
            };
            if let (Some(Token::Ident(name)), Some(Token::Ident(next))) =
                (self.tokens.get(name_at), self.tokens.get(name_at + 1))
                && next == "as"
                && let Some(&(low, high)) = widths.get(name)
            {
                let value = *self.environment.get(name)?;
                self.operand_reads_parameter = true;
                let value = if negated { value.checked_neg()? } else { value };
                self.position = name_at + 1;
                return self.apply_casts(value, low, high);
            }
        }
        if let Some((close, low, high)) = self.cast_operand_group() {
            return self.parse_cast_operand_group(close, low, high);
        }
        let value = self.parse_unary()?;
        if self.peek_ident() == Some("as") {
            return None;
        }
        Some(value)
    }

    /// #17347: the closing parenthesis and the operand width of a
    /// parenthesized cast operand at the cursor (`(b - 48) as u64`), when its
    /// type is known exactly. Inside the group stand only parameters, integer
    /// literals, parentheses and `+ - * / %`, at least one parameter, and
    /// every parameter has the same declared width. Rust's integer arithmetic
    /// takes two operands of one type and converts none, so every value in
    /// such a group, each literal included, has that width. `None` for any
    /// other group, and when no `as` follows it.
    fn cast_operand_group(&self) -> Option<(usize, i128, i128)> {
        let widths = self.widths?;
        if self.peek_symbol() != Some("(") {
            return None;
        }
        let mut depth = 0usize;
        let mut shared: Option<(i128, i128)> = None;
        let mut close = None;
        for (offset, token) in self.tokens.get(self.position..)?.iter().enumerate() {
            match token {
                Token::Symbol("(") => depth += 1,
                Token::Symbol(")") => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        close = Some(self.position + offset);
                        break;
                    }
                }
                Token::Symbol("+" | "-" | "*" | "/" | "%") | Token::Int(_) => {}
                Token::Ident(name) => {
                    let width = *widths.get(name)?;
                    if shared.is_some_and(|seen| seen != width) {
                        return None;
                    }
                    shared = Some(width);
                }
                Token::Symbol(_) => return None,
            }
        }
        let close = close?;
        let (low, high) = shared?;
        match self.tokens.get(close + 1) {
            Some(Token::Ident(next)) if next == "as" => Some((close, low, high)),
            _ => None,
        }
    }

    /// Evaluate the group [`Self::cast_operand_group`] found, with every
    /// result and literal inside it held to the operand width `low..=high`
    /// (a value outside it is one the real owner overflows on), then apply
    /// the cast chain that follows.
    fn parse_cast_operand_group(&mut self, close: usize, low: i128, high: i128) -> Option<Value> {
        let outer = (self.range, self.literal_range, self.uniform, self.widths);
        self.range = Some((low, high));
        self.literal_range = Some((low, high));
        self.uniform = None;
        self.widths = None;
        self.position += 1;
        let inner = self.parse_expression();
        (self.range, self.literal_range, self.uniform, self.widths) = outer;
        let Value::Int(value) = inner? else {
            return None;
        };
        if self.position != close {
            return None;
        }
        self.position += 1;
        self.apply_casts(value, low, high)
    }

    /// Apply the `as` chain at the cursor to `value`, whose type has the
    /// range `low..=high`. Each step's operand must fit its type (a negation
    /// of the minimum overflows), and the last target must be the width
    /// later results are checked against.
    fn apply_casts(&mut self, mut value: i128, mut low: i128, mut high: i128) -> Option<Value> {
        while self.peek_ident() == Some("as") {
            if !(low..=high).contains(&value) {
                return None;
            }
            self.position += 1;
            let Some(Token::Ident(target)) = self.tokens.get(self.position) else {
                return None;
            };
            (low, high) = declared_integer_range(target)?;
            self.position += 1;
            value = wrap_to_width(value, low, high);
        }
        if self.range != Some((low, high)) {
            return None;
        }
        Some(Value::Int(value))
    }

    fn parse_unary(&mut self) -> Option<Value> {
        if self.eat_symbol("-") {
            let operand = self
                .take_literal_operand()
                .map(Value::Int)
                .or_else(|| self.parse_unary())?;
            let Value::Int(value) = operand else {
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

    /// Rust admits the signed minimum when unary minus applies directly to
    /// a literal, including through parentheses. A method call binds first,
    /// so its receiver must pass the ordinary positive literal check.
    fn take_literal_operand(&mut self) -> Option<i128> {
        let tokens = self.tokens.get(self.position..)?;
        let parens = tokens
            .iter()
            .take_while(|token| matches!(token, Token::Symbol("(")))
            .count();
        let [Token::Int(value), rest @ ..] = tokens.get(parens..)? else {
            return None;
        };
        let (closing, tail) = rest.split_at_checked(parens)?;
        if !closing
            .iter()
            .all(|token| matches!(token, Token::Symbol(")")))
            || matches!(tail.first(), Some(Token::Symbol(".")))
        {
            return None;
        }
        self.position = self.tokens.len() - tail.len();
        Some(*value)
    }

    /// The std integer methods that the fold evaluates, on an integer value. Their receivers are integers by
    /// construction (every bound name and literal is one), so the std
    /// integer methods are the ones that run.
    fn parse_integer_method(&mut self, receiver: Value) -> Option<Value> {
        let Value::Int(receiver) = receiver else {
            return None;
        };
        let name = self.peek_ident()?.to_string();
        self.position += 1;
        self.expect_symbol("(")?;
        // #17872: the sign tests take no argument and cannot overflow.
        if matches!(name.as_str(), "is_positive" | "is_negative") {
            self.expect_symbol(")")?;
            return Some(Value::Bool(if name == "is_positive" {
                receiver > 0
            } else {
                receiver < 0
            }));
        }
        // #21394: `abs` of the minimum overflows, so it needs the receiver's
        // own range, as the saturating forms below do.
        if matches!(name.as_str(), "abs" | "signum") {
            self.expect_symbol(")")?;
            let value = if name == "abs" {
                let (low, high) = self.uniform?;
                let value = receiver.checked_abs()?;
                (low..=high).contains(&value).then_some(value)?
            } else {
                receiver.signum()
            };
            return Some(Value::Int(self.check_range(value)?));
        }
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
            "abs_diff" => receiver.checked_sub(argument)?.checked_abs()?,
            // A zero divisor panics, and `-1` overflows at the minimum.
            "rem_euclid" if argument > 0 => receiver.checked_rem_euclid(argument)?,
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
                let value = self.check_literal(*value)?;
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
                // the fold's scope; only bound parameters evaluate, and a
                // call to a resolved helper (#18353).
                match self.peek_symbol() {
                    Some("(") => {
                        let helpers = self.helpers?;
                        if let Some(own) = helpers.self_calls().filter(|own| own.is_named(&name)) {
                            let arguments = self.parse_call_arguments()?;
                            return own.fold(&arguments, helpers);
                        }
                        return self.parse_helper_call(helpers.body(&name)?);
                    }
                    Some("::") => return None,
                    _ => {}
                }
                if let Some(&value) = self.environment.get(&name) {
                    self.operand_reads_parameter = true;
                    return Some(Value::Int(value));
                }
                self.bools
                    .and_then(|bools| bools.get(&name).copied())
                    .map(Value::Bool)
            }
            _ => None,
        }
    }

    /// #18353: the helper name has been consumed; fold each argument to an
    /// integer and the helper's own text at those values. The helper is
    /// folded without helpers of its own, under its own declared widths.
    fn parse_helper_call(&mut self, body: &str) -> Option<Value> {
        let arguments = self.parse_call_arguments()?;
        helper_call::fold_helper_call(body, &arguments, self.range).map(Value::Int)
    }

    /// The parenthesized arguments of a call, each folded to an integer.
    fn parse_call_arguments(&mut self) -> Option<Vec<i128>> {
        self.expect_symbol("(")?;
        let mut arguments = Vec::new();
        while !self.eat_symbol(")") {
            let Value::Int(argument) = self.parse_expression()? else {
                return None;
            };
            arguments.push(argument);
            if !self.eat_symbol(",") {
                self.expect_symbol(")")?;
                break;
            }
        }
        Some(arguments)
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

const INTEGER_TYPE_SUFFIXES: &[&str] = &[
    "u128", "i128", "u64", "i64", "u32", "i32", "u16", "i16", "u8", "i8", "usize", "isize",
];

/// Whether `expected` is a plain integer literal that fits the width its suffix
/// names, or the comparison's declared integer return when unsuffixed (`i32`
/// only when neither is known). With `overflowing_literals` allowed the
/// compiler may wrap a larger spelling, so an out-of-range literal must not
/// drive the neither-version withhold (#19785 review).
fn expected_integer_literal_fits_its_spelling(
    expected: &str,
    unsuffixed_comparison_suffix: Option<&str>,
) -> Option<bool> {
    let text = compact_integer_literal_spelling(expected);
    let suffix = INTEGER_TYPE_SUFFIXES
        .iter()
        .find(|suffix| text.ends_with(*suffix))
        .copied();
    let body = suffix
        .and_then(|suffix| text.strip_suffix(suffix))
        .map(|digits| digits.trim_end_matches('_'))
        .unwrap_or(text.as_str());
    let negative = body.strip_prefix('-').is_some();
    if negative && suffix.is_some_and(|suffix| suffix.starts_with('u')) {
        return Some(false);
    }
    if !body
        .trim_start_matches('-')
        .starts_with(|ch: char| ch.is_ascii_digit())
    {
        return None;
    }
    let value = integer_literal_magnitude(body)?;
    let range_suffix = suffix.or(unsuffixed_comparison_suffix);
    let (low, high) = integer_type_range(range_suffix);
    Some(low <= value && value <= high)
}

/// Whether each integer literal inside the operand `expected` fits the width
/// its suffix names, or the comparison's when unsuffixed. An operand that does
/// not parse, or a literal whose value is not read, does not fit (#19861
/// review).
fn every_integer_literal_fits(expected: &str, unsuffixed_comparison_suffix: Option<&str>) -> bool {
    let Some(expression) = parse_clean_expression(expected) else {
        return false;
    };
    let mut literals = expression
        .syntax()
        .descendants()
        .filter_map(ast::Literal::cast);
    literals.all(|literal| match literal.kind() {
        ast::LiteralKind::IntNumber(number) => {
            let (_, high) = integer_type_range(number.suffix().or(unsuffixed_comparison_suffix));
            number
                .value()
                .ok()
                .and_then(|value| i128::try_from(value).ok())
                .is_some_and(|value| value <= high)
        }
        _ => true,
    })
}

/// Comments, whitespace and parentheses around an expected integer operand are
/// stripped before suffix and magnitude checks (#19861 review).
fn compact_integer_literal_spelling(expected: &str) -> String {
    let masked = crate::analysis::extract::mask_comments_and_strings(expected);
    masked
        .chars()
        .filter(|ch| !ch.is_whitespace() && !matches!(ch, '(' | ')'))
        .collect()
}

/// The owner's declared primitive integer return type, when the fold knows its
/// width, used to infer unsuffixed expected literals at `assert_eq!`.
fn owner_comparison_integer_suffix(owner_text: &str) -> Option<&'static str> {
    let parse = parse_clean_source_file(owner_text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let declared = function.ret_type()?.ty()?.syntax().text().to_string();
    let compact = declared.replace(' ', "");
    let declared = compact.strip_prefix("->").unwrap_or(compact.as_str());
    match declared {
        "u8" => Some("u8"),
        "u16" => Some("u16"),
        "u32" => Some("u32"),
        "u64" => Some("u64"),
        "i8" => Some("i8"),
        "i16" => Some("i16"),
        "i32" => Some("i32"),
        "i64" => Some("i64"),
        _ => None,
    }
}

fn integer_type_range(suffix: Option<&str>) -> (i128, i128) {
    match suffix {
        Some("u8") => (0, i128::from(u8::MAX)),
        Some("i8") => (i128::from(i8::MIN), i128::from(i8::MAX)),
        Some("u16") => (0, i128::from(u16::MAX)),
        Some("i16") => (i128::from(i16::MIN), i128::from(i16::MAX)),
        Some("u32") => (0, i128::from(u32::MAX)),
        Some("usize") => (0, i128::from(u64::MAX)),
        Some("i32") => (i128::from(i32::MIN), i128::from(i32::MAX)),
        Some("isize") => (i128::from(i64::MIN), i128::from(i64::MAX)),
        Some("u64") => (0, i128::from(u64::MAX)),
        Some("i64") => (i128::from(i64::MIN), i128::from(i64::MAX)),
        Some("u128") => (0, i128::MAX),
        Some("i128") => (i128::MIN, i128::MAX),
        None => (i128::from(i32::MIN), i128::from(i32::MAX)),
        _ => (i128::MIN, i128::MAX),
    }
}

fn integer_literal_magnitude(literal: &str) -> Option<i128> {
    let digits = literal.replace('_', "");
    let (negative, body) = match digits.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, digits.as_str()),
    };
    let lowered = body.to_ascii_lowercase();
    let magnitude = if let Some(hex) = lowered.strip_prefix("0x") {
        i128::from_str_radix(hex, 16).ok()?
    } else if let Some(bin) = lowered.strip_prefix("0b") {
        i128::from_str_radix(bin, 2).ok()?
    } else if let Some(oct) = lowered.strip_prefix("0o") {
        i128::from_str_radix(oct, 8).ok()?
    } else {
        lowered.parse::<i128>().ok()?
    };
    // `-(-170141183460469231731687303715884105728)` compacts to two signs.
    if negative {
        magnitude.checked_neg()
    } else {
        Some(magnitude)
    }
}

/// Fold a standalone expression (an assertion operand) with no bound names.
fn fold_expression(text: &str, environment: &BTreeMap<String, i128>) -> Option<i128> {
    fold_expression_with_width(text, environment, None)
}

/// Fold an independently typed integer vector payload. All intermediate
/// results and literals must fit the declared element width.
pub(in crate::analysis) fn fold_integer_payload(
    text: &str,
    environment: &BTreeMap<String, i128>,
    ty: &str,
) -> Option<i128> {
    let (low, high) = declared_integer_range(ty)?;
    // Rust permits out-of-range input literals when their lint is allowed.
    // Their source magnitude is then different from the actual typed input.
    if environment
        .values()
        .any(|value| !(low..=high).contains(value))
    {
        return None;
    }
    fold_expression_with_width(text, environment, Some((low, high)))
}

fn fold_expression_with_width(
    text: &str,
    environment: &BTreeMap<String, i128>,
    width: Option<(i128, i128)>,
) -> Option<i128> {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let tokens = tokenize(&masked)?;
    let mut parser = Parser {
        tokens: &tokens,
        position: 0,
        environment,
        bools: None,
        range: width,
        literal_range: width,
        uniform: None,
        widths: None,
        helpers: None,
        operand_width: OperandWidth::Result,
        operand_span: None,
        operand_reads_parameter: false,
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
/// name a bare owner call with literal arguments (integers, `true`, `false`),
/// the owner rebinds or mutates a parameter, or a condition does not fold.
/// `Some(false)` only when every condition on the path folds and one of them
/// is not the taken branch, so a caller can withhold credit without guessing.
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
    seam_branch_reached_in(
        owner,
        seam_expression,
        seam_line,
        oracle_text,
        test.body.as_str(),
    )
}

/// [`seam_branch_reached_by_call`] over a test body given as text.
fn seam_branch_reached_in(
    owner: &FunctionSummary,
    seam_expression: &str,
    seam_line: usize,
    oracle_text: &str,
    test_body: &str,
) -> Option<bool> {
    // The assertion may pin a local the call was bound to
    // (`let got = owner(..); assert_eq!(got, 50)`), so resolve the compared
    // operands through their `let` initializers before looking for the call.
    let call_arguments = single_compared_owner_call_in(owner, oracle_text, test_body, true)?;
    let mut values = Vec::with_capacity(call_arguments.len());
    for argument in &call_arguments {
        values.push(match argument.trim() {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            text => Value::Int(fold_expression(text, &BTreeMap::new())?),
        });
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

/// [`seam_branch_reached_by_call`] for an integration test that spells the
/// owner through its package's own library path with no `use`
/// (`pkg::owner(..)`, #20682). `qualified_owner_path` gives the path the test
/// is established to call the owner by; that spelling is read as the bare
/// call. It is asked only for a seam some `if` arm holds, because finding the
/// path scans files. `None` when the assertion or the `let` it reads does not
/// spell that path.
pub(super) fn seam_branch_reached_by_qualified_call(
    owner: &FunctionSummary,
    seam_expression: &str,
    seam_line: usize,
    oracle_text: &str,
    test: &TestSummary,
    qualified_owner_path: impl FnOnce() -> Option<String>,
) -> Option<bool> {
    let seam_body_line = seam_line.checked_sub(owner.start_line)? + 1;
    if !branch_index::owner_branch_index(owner.body.as_str())
        .as_ref()
        .as_ref()?
        .holds(seam_expression, seam_body_line)
    {
        return None;
    }
    let path = qualified_owner_path()?;
    let (oracle_text, test_body) = spell_owner_bare(owner, oracle_text, Some(&path), test)?;
    seam_branch_reached_in(owner, seam_expression, seam_line, &oracle_text, &test_body)
}

/// The arguments of the one owner call among the assertion's compared
/// operands, read through a `let` the assertion pins when there is one.
/// `None` when no operand or more than one operand calls the owner, or when
/// an operand names an owner call neither parser resolves (`owner(50, 100) /
/// 2`), which leaves one compared value unknown (#14496 review). With
/// `through_wrapper`, a value-transparent single-identifier wrapper
/// (`wrapper(owner(..))`) counts too.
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
    let spelled = spell_owner_bare(owner, oracle_text, qualified_owner_path, test);
    let (oracle_text, test_body) = match &spelled {
        Some((oracle, body)) => (oracle.as_str(), body.as_str()),
        None => (oracle_text, test.body.as_str()),
    };
    tail_reach(
        owner,
        SeamTail::IfBranch(seam_expression),
        seam_line,
        oracle_text,
        test_body,
        constant,
    )
    .unwrap_or(false)
}

fn fold_body_let(
    let_stmt: &ast::LetStmt,
    fold: &TailReachFold<'_>,
    ints: &mut BTreeMap<String, i128>,
    bools: &mut BTreeMap<String, bool>,
) -> Option<()> {
    let ast::Pat::IdentPat(ident) = let_stmt.pat()? else {
        return None;
    };
    if ident.pat().is_some() || ident.mut_token().is_some() || let_stmt.let_else().is_some() {
        return None;
    }
    let name = ident.name()?.text().to_string();
    let text = let_stmt.initializer()?.syntax().text().to_string();
    match fold(&text, ints, bools)? {
        Value::Int(value) => {
            bools.remove(&name);
            ints.insert(name, value);
        }
        Value::Bool(value) => {
            ints.remove(&name);
            bools.insert(name, value);
        }
    }
    Some(())
}

fn return_tuple_expr_on_seam(
    return_expr: &ast::ReturnExpr,
    target: &str,
    seam_body_line: usize,
    body: &str,
) -> Option<ast::TupleExpr> {
    let value = return_expr.expr()?;
    let ast::Expr::TupleExpr(tuple) = value else {
        return None;
    };
    if line_of_offset(body, usize::from(return_expr.syntax().text_range().start()))
        != seam_body_line
    {
        return None;
    }
    (normalized_expression(&tuple.syntax().text().to_string()) == target).then_some(tuple)
}

fn if_then_return_tuple_on_seam(
    guard: &ast::IfExpr,
    target: &str,
    seam_body_line: usize,
    body: &str,
) -> Option<String> {
    if guard.else_branch().is_some() {
        return None;
    }
    let then = guard.then_branch()?;
    let return_expr = then.tail_expr().and_then(|expr| match expr {
        ast::Expr::ReturnExpr(return_expr) => Some(return_expr),
        _ => None,
    });
    let return_expr = if let Some(return_expr) = return_expr {
        return_expr
    } else {
        let mut statements = then.statements();
        let (Some(statement), None) = (statements.next(), statements.next()) else {
            return None;
        };
        let ast::Stmt::ExprStmt(expr_stmt) = statement else {
            return None;
        };
        let ast::Expr::ReturnExpr(return_expr) = expr_stmt.expr()? else {
            return None;
        };
        return_expr
    };
    return_tuple_expr_on_seam(&return_expr, target, seam_body_line, body)?;
    Some(guard.condition()?.syntax().text().to_string())
}

fn pat_matches_folded_value(pattern: &ast::Pat, value: &Value) -> Option<bool> {
    match pattern {
        ast::Pat::LiteralPat(literal) => match value {
            Value::Int(int) => {
                let folded =
                    fold_expression(&literal.syntax().text().to_string(), &BTreeMap::new())?;
                Some(folded == *int)
            }
            Value::Bool(boolean) => {
                let text = literal.syntax().text().to_string();
                Some((text == "true" && *boolean) || (text == "false" && !*boolean))
            }
        },
        ast::Pat::WildcardPat(_) => Some(true),
        _ => None,
    }
}

fn match_arm_return_tuple_reached(
    matched: &ast::MatchExpr,
    target: &str,
    seam_body_line: usize,
    body: &str,
    fold: &TailReachFold<'_>,
    ints: &BTreeMap<String, i128>,
    bools: &BTreeMap<String, bool>,
) -> Option<bool> {
    let scrut_text = matched.expr()?.syntax().text().to_string();
    let scrut_value = fold(&scrut_text, ints, bools)?;
    for arm in matched.match_arm_list()?.arms() {
        if arm.guard().is_some() {
            return None;
        }
        let pattern = arm.pat()?;
        if !pat_matches_folded_value(&pattern, &scrut_value)? {
            continue;
        }
        let expr = arm.expr()?;
        let return_expr = match expr {
            ast::Expr::ReturnExpr(return_expr) => return_expr,
            ast::Expr::BlockExpr(block) => match block.tail_expr() {
                Some(ast::Expr::ReturnExpr(return_expr)) => return_expr,
                _ => return Some(false),
            },
            _ => return Some(false),
        };
        return Some(
            return_tuple_expr_on_seam(&return_expr, target, seam_body_line, body).is_some(),
        );
    }
    None
}

/// #16006: whether a call reaches a tuple returned from a statement before the
/// body tail (`if guard { return .. }`, a `match` arm `return`, etc.).
fn statement_returned_tuple_reach(
    block: &ast::BlockExpr,
    target: &str,
    seam_body_line: usize,
    body: &str,
    fold: &TailReachFold<'_>,
    ints: &mut BTreeMap<String, i128>,
    bools: &mut BTreeMap<String, bool>,
) -> Option<bool> {
    for statement in block.statements() {
        match statement {
            ast::Stmt::LetStmt(let_stmt) => fold_body_let(&let_stmt, fold, ints, bools)?,
            ast::Stmt::ExprStmt(expr_stmt) => match expr_stmt.expr()? {
                ast::Expr::IfExpr(guard) => {
                    if let Some(condition) =
                        if_then_return_tuple_on_seam(&guard, target, seam_body_line, body)
                    {
                        return bool_value(fold(&condition, ints, bools)?);
                    }
                    if guard.else_branch().is_some() {
                        return None;
                    }
                    let condition = guard.condition()?.syntax().text().to_string();
                    if bool_value(fold(&condition, ints, bools)?)? {
                        return Some(false);
                    }
                }
                ast::Expr::MatchExpr(matched) => {
                    if let Some(reached) = match_arm_return_tuple_reached(
                        &matched,
                        target,
                        seam_body_line,
                        body,
                        fold,
                        ints,
                        bools,
                    ) {
                        return Some(reached);
                    }
                    return None;
                }
                _ => return None,
            },
            ast::Stmt::Item(_) => return None,
        }
    }
    None
}

/// #16006: [`return_seam_tail_reached_by_call`] for an owner whose body tail
/// is one tuple holding the changed comparison: whether the oracle's call
/// statically passes every earlier guard and returns that tuple. The rules
/// are the same, except that no `if` chain selects the tail and an expected
/// tuple literal is read component by component.
pub(in crate::analysis) fn returned_tuple_tail_reached_by_call(
    owner: &FunctionSummary,
    tuple_text: &str,
    tuple_line: usize,
    oracle_text: &str,
    qualified_owner_path: Option<&str>,
    test: &TestSummary,
    constant: &dyn Fn(&str) -> Option<(String, String)>,
) -> bool {
    let spelled = spell_owner_bare(owner, oracle_text, qualified_owner_path, test);
    let (oracle_text, test_body) = match &spelled {
        Some((oracle, body)) => (oracle.as_str(), body.as_str()),
        None => (oracle_text, test.body.as_str()),
    };
    tail_reach(
        owner,
        SeamTail::Tuple(tuple_text),
        tuple_line,
        oracle_text,
        test_body,
        constant,
    )
    .unwrap_or(false)
}

/// #20277: the argument texts of the one owner call the assertion compares,
/// read through a `let` the assertion pins, with the owner's own-crate
/// `qualified_owner_path` spelled bare. `None` when no compared operand or
/// more than one calls the owner. It reads only the call's spelling and
/// decides nothing about which function the call reaches.
pub(in crate::analysis) fn compared_owner_call_arguments(
    owner: &FunctionSummary,
    oracle_text: &str,
    qualified_owner_path: Option<&str>,
    test: &TestSummary,
) -> Option<Vec<String>> {
    match spell_owner_bare(owner, oracle_text, qualified_owner_path, test) {
        Some((oracle, body)) => single_compared_owner_call_in(owner, &oracle, &body, false),
        None => single_compared_owner_call_in(owner, oracle_text, test.body.as_str(), false),
    }
}

/// #23526: the arguments of the one owner call a `matches!` assertion reads
/// as its scrutinee: `assert!(matches!(owner(..), PATTERN))` or
/// `assert_matches!(owner(..), PATTERN)`, the scrutinee written in place or
/// bound by the one `let` the macro names. [`compared_owner_call_arguments`]
/// reads an equality only, so a variant pin on a call that leaves the owner
/// before the changed line had no reader.
///
/// `None`, which keeps the reading the assertion had, when:
/// - the pattern has an `if` guard: a guard is code, and it may itself
///   check a call that does run the changed line;
/// - the scrutinee is a binding that may hold another value by then
///   ([`binding_may_be_rebound`]);
/// - the test binds the owner's own name (`let owner = |..| ..`, a nested
///   `fn owner`), so the call may not be the owner's;
/// - the assertion is any other shape, a negated or compound `matches!`
///   included.
pub(in crate::analysis) fn matched_owner_call_arguments(
    owner: &FunctionSummary,
    oracle_text: &str,
    qualified_owner_path: Option<&str>,
    test: &TestSummary,
) -> Option<Vec<String>> {
    let spelled = spell_owner_bare(owner, oracle_text, qualified_owner_path, test);
    let (oracle_text, test_body) = match &spelled {
        Some((oracle, body)) => (oracle.as_str(), body.as_str()),
        None => (oracle_text, test.body.as_str()),
    };
    let scrutinee = unguarded_matches_scrutinee(oracle_text)?;
    if test_binds_name(test_body, &owner.name, test.name == owner.name) {
        return None;
    }
    let [operand] =
        <[ResolvedOperand; 1]>::try_from(resolve_operands(vec![scrutinee], oracle_text, test_body))
            .ok()?;
    if operand
        .binding
        .as_deref()
        .is_some_and(|name| binding_may_be_rebound(test_body, name))
    {
        return None;
    }
    owner_call_arguments(&operand.text, &owner.name)
}

/// The scrutinee of `assert!(matches!(SCRUTINEE, PATTERN) [, message])` or
/// `assert_matches!(SCRUTINEE, PATTERN [, message])` (their `debug_`
/// spellings and the `std`/`core` paths the shared macro reader accepts),
/// when `PATTERN` has no `if` guard. The inner `matches!` must be the whole
/// asserted condition, so `!matches!(..)` and `matches!(..) && other` are
/// `None`.
fn unguarded_matches_scrutinee(oracle_text: &str) -> Option<String> {
    use crate::analysis::extract::complete_macro_arguments;
    let mut arguments = ["assert_matches!", "debug_assert_matches!"]
        .into_iter()
        .find_map(|name| complete_macro_arguments(oracle_text, name))
        .or_else(|| {
            let condition = ["assert!", "debug_assert!"].into_iter().find_map(|name| {
                complete_macro_arguments(oracle_text, name)?
                    .into_iter()
                    .next()
            })?;
            complete_macro_arguments(&condition, "matches!").filter(|inner| inner.len() == 2)
        })?
        .into_iter();
    let scrutinee = arguments.next()?;
    let pattern = crate::analysis::mask_comments_and_strings(&arguments.next()?);
    let ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let guarded = pattern.match_indices("if").any(|(at, word)| {
        !pattern[..at].chars().next_back().is_some_and(ident)
            && !pattern[at + word.len()..].starts_with(ident)
    });
    (!guarded).then_some(scrutinee)
}

/// Whether `body` declares `name` itself: in a `let` pattern, in a `for`
/// pattern, as a nested `fn name`, or as the alias of a `use .. as name`.
/// Comments and strings are masked. Conservative: any `let` statement that
/// spells the name before its `=` counts. A closure parameter of that name
/// is not read. `own_header` says the test function itself has this name,
/// so one `fn name` is its own header and only a second one counts.
fn test_binds_name(body: &str, name: &str, own_header: bool) -> bool {
    let masked = crate::analysis::mask_comments_and_strings(body);
    let ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let names = |text: &str| {
        text.match_indices(name).any(|(at, _)| {
            !text[..at].chars().next_back().is_some_and(ident)
                && !text[at + name.len()..].starts_with(ident)
        })
    };
    let after_keyword = |word: &'static str| -> Vec<&str> {
        masked
            .match_indices(word)
            .filter_map(|(at, _)| {
                let after = &masked[at + word.len()..];
                (!masked[..at].chars().next_back().is_some_and(ident) && !after.starts_with(ident))
                    .then_some(after)
            })
            .collect()
    };
    let declared = |after: &str| {
        after
            .trim_start()
            .strip_prefix(name)
            .is_some_and(|rest| !rest.starts_with(ident))
    };
    after_keyword("let").into_iter().any(|after| {
        let pattern = after.find(['=', ';']).map_or(after, |end| &after[..end]);
        names(pattern)
    }) || after_keyword("for").into_iter().any(|after| {
        // `impl Trait for Type` has no ` in ` before its `{`.
        let header = after.find(['{', ';']).map_or(after, |end| &after[..end]);
        header.find(" in ").is_some_and(|end| names(&header[..end]))
    }) || after_keyword("as").into_iter().any(&declared)
        || after_keyword("fn")
            .into_iter()
            .filter(|after| declared(after))
            .count()
            > usize::from(own_header)
}

/// `qualified_owner_path` is the one path the caller established as the
/// owner's own-crate spelling (`pkg::owner`). The assertion and the test
/// body are read with that path spelled bare, together, so a `let` the
/// assertion names is still found by the assertion's own position. `None`
/// when there is no such path or neither text spells it.
fn spell_owner_bare(
    owner: &FunctionSummary,
    oracle_text: &str,
    qualified_owner_path: Option<&str>,
    test: &TestSummary,
) -> Option<(String, String)> {
    qualified_owner_path.and_then(|path| {
        let oracle = spell_path_bare(oracle_text, path, &owner.name);
        let body = spell_path_bare(test.body.as_str(), path, &owner.name);
        (oracle.is_some() || body.is_some()).then(|| {
            (
                oracle.unwrap_or_else(|| oracle_text.to_string()),
                body.unwrap_or_else(|| test.body.as_str().to_string()),
            )
        })
    })
}

/// #16968: the bare owner call and the expected operand of the equality
/// [`return_seam_tail_reached_by_call`] reads. The owner call must itself be
/// spelled with the own-crate `qualified_owner_path` (directly, or in the
/// initializer of the `let` the assertion names): a qualified call
/// elsewhere in the test does not lend its identity to a bare call, which
/// may name a same-named item of the test file. A compared binding that may
/// be rebound (declared `mut`, or bound again by a `for` pattern) is
/// refused, since a later write (`(got,) = ..`, `got.clone_from(..)`) or
/// the loop item may replace the owner's value. `None` unless the
/// assertion compares exactly one such owner call with one other operand.
/// This only reports the operands; it decides nothing, so a caller pairs it
/// with the reached-tail pin and asks the owner pin's closed reader whether
/// the pin names one of the two versions' values.
pub(in crate::analysis) fn reached_tail_pin_operands(
    owner: &FunctionSummary,
    oracle_text: &str,
    qualified_owner_path: Option<&str>,
    test: &TestSummary,
) -> Option<(String, String)> {
    let path = qualified_owner_path?;
    let body = test.body.as_str();
    let operands = assertion_operands(oracle_text, body);
    let [first, second] = <[ResolvedOperand; 2]>::try_from(operands).ok()?;
    if [&first, &second].into_iter().any(|operand| {
        operand
            .binding
            .as_deref()
            .is_some_and(|name| binding_may_be_rebound(body, name))
    }) {
        return None;
    }
    let qualified_call = |text: &str| {
        spell_path_bare(text.trim(), path, &owner.name)
            .filter(|bare| owner_call_arguments(bare, &owner.name).is_some())
    };
    let names_owner = |text: &str| {
        owner_call_arguments(text.trim(), &owner.name).is_some()
            || spell_path_bare(text.trim(), path, &owner.name).is_some()
    };
    match (qualified_call(&first.text), qualified_call(&second.text)) {
        (Some(call), None) if !names_owner(&second.text) => {
            Some((call, second.text.trim().to_string()))
        }
        (None, Some(call)) if !names_owner(&first.text) => {
            Some((call, first.text.trim().to_string()))
        }
        _ => None,
    }
}

/// Whether `body` may give `name` another value than its plain `let`
/// initializer: a `mut name` binder anywhere (`let mut name`,
/// `let (mut name, _)`, `for mut name`), or a `for` pattern that binds
/// `name` (`for name in ..` shadows the `let` inside the loop). Comments and
/// strings are masked. Conservative: any such binder counts.
fn binding_may_be_rebound(body: &str, name: &str) -> bool {
    let masked = crate::analysis::mask_comments_and_strings(body);
    let ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let keyword_at = |word: &'static str| -> Vec<&str> {
        masked
            .match_indices(word)
            .filter_map(|(at, _)| {
                let after = &masked[at + word.len()..];
                (!masked[..at].chars().next_back().is_some_and(ident) && !after.starts_with(ident))
                    .then_some(after)
            })
            .collect()
    };
    let names = |text: &str| {
        text.match_indices(name).any(|(at, _)| {
            !text[..at].chars().next_back().is_some_and(ident)
                && !text[at + name.len()..].starts_with(ident)
        })
    };
    keyword_at("mut").into_iter().any(|after| {
        after
            .trim_start()
            .strip_prefix(name)
            .is_some_and(|rest| !rest.starts_with(ident))
    }) || keyword_at("for").into_iter().any(|after| {
        let pattern = after.find(" in ").map_or(after, |end| &after[..end]);
        names(pattern)
    })
}

/// `text` with every occurrence of `path` that is a whole path (not the tail
/// of a longer one such as `other::pkg::owner`, nor the head of another item
/// such as `pkg::owner_v2`) replaced by `name`. `None` when there is none.
fn spell_path_bare(text: &str, path: &str, name: &str) -> Option<String> {
    let continues_a_path = |ch: char| ch == ':' || ch == '_' || crate::analysis::is_name_letter(ch);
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

/// The body tail [`tail_reach`] looks for.
#[derive(Clone, Copy)]
enum SeamTail<'a> {
    /// The tail of one branch of the `if` chain that ends the body.
    IfBranch(&'a str),
    /// The tuple that ends the body.
    Tuple(&'a str),
    /// One closed value wherever the owner returns it: the body's tail, the
    /// tail of an `if` branch there, or the `return` of a guard (#20467).
    Value(&'a str),
}

/// Whether `text` is a value the test writes out itself.
fn is_fixed_value(text: &str) -> bool {
    matches!(text, "true" | "false") || fold_expression(text, &BTreeMap::new()).is_some()
}

/// Whether `text` is a tuple literal of [`is_fixed_value`] components.
fn is_fixed_tuple(text: &str) -> bool {
    text.strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .is_some_and(|inside| {
            let components = super::split_top_level_commas(inside);
            components.len() > 1
                && components
                    .iter()
                    .all(|component| is_fixed_value(component.trim()))
        })
}

fn tail_reach(
    owner: &FunctionSummary,
    seam: SeamTail<'_>,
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
            && !is_fixed_value(text)
            && !(matches!(seam, SeamTail::Tuple(_)) && is_fixed_tuple(text))
        {
            return None;
        }
    }
    call_reaches_tail(owner, seam, seam_line, &call_arguments, constant)
}

/// Whether a call of the owner with `call_arguments` statically runs it into
/// `seam` on `seam_line`. `None` when any part of the way there does not
/// fold.
fn call_reaches_tail(
    owner: &FunctionSummary,
    seam: SeamTail<'_>,
    seam_line: usize,
    call_arguments: &[String],
    constant: &dyn Fn(&str) -> Option<(String, String)>,
) -> Option<bool> {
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
    // A closed value is judged at the declared return type by its own reader.
    let judged_return = matches!(seam, SeamTail::Value(_))
        .then(|| function.ret_type())
        .flatten()
        .map(|ret| ret.syntax().text_range());
    if function
        .syntax()
        .descendants()
        .filter_map(ast::PathType::cast)
        .filter(|path| {
            !judged_return.is_some_and(|range| range.contains_range(path.syntax().text_range()))
        })
        .any(|path| {
            !matches!(
                path.syntax().text().to_string().trim(),
                "bool" | "u8" | "u16" | "u32" | "u64" | "i8" | "i16" | "i32" | "i64"
            )
        })
    {
        return None;
    }
    for ((name, ty), argument) in names.into_iter().zip(&types).zip(call_arguments) {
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
    let body = owner.body.as_str();
    let seam_body_line = seam_line.checked_sub(owner.start_line)? + 1;
    // The seam is the body's own tuple tail, or the tail of one branch of the
    // `if` chain that is itself the body's tail expression.
    let (target, tail_if) = match (seam, block.tail_expr()?) {
        (SeamTail::IfBranch(text) | SeamTail::Value(text), ast::Expr::IfExpr(tail_if)) => {
            (normalized_expression(text), Some(tail_if))
        }
        (SeamTail::Tuple(text), tail_expr) => {
            let target = normalized_expression(text);
            let tuple_on_tail = match tail_expr {
                ast::Expr::TupleExpr(tuple) => {
                    normalized_expression(&tuple.syntax().text().to_string()) == target
                        && line_of_offset(body, usize::from(tuple.syntax().text_range().start()))
                            == seam_body_line
                }
                _ => false,
            };
            if !tuple_on_tail {
                return statement_returned_tuple_reach(
                    &block,
                    &target,
                    seam_body_line,
                    body,
                    &fold,
                    &mut ints,
                    &mut bools,
                );
            }
            (target, None)
        }
        (SeamTail::Value(text), _) => (normalized_expression(text), None),
        _ => return None,
    };
    let returns_value = matches!(seam, SeamTail::Value(_));
    let value_on_seam = |value: &ast::Expr| {
        normalized_expression(&value.syntax().text().to_string()) == target
            && line_of_offset(body, usize::from(value.syntax().text_range().start()))
                == seam_body_line
    };
    let value_is_tail = returns_value && block.tail_expr().is_some_and(|tail| value_on_seam(&tail));
    let mut chain = Vec::new();
    let mut current = tail_if;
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
    if seam_branch.is_none() && !chain.is_empty() && !returns_value {
        return None;
    }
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
                    return returns_value.then(|| {
                        arm_value::sole_returned_value(&guard)
                            .is_some_and(|value| value_on_seam(&value))
                    });
                }
            }
            ast::Stmt::Item(_) => return None,
        }
    }
    let Some((seam_position, through_then)) = seam_branch else {
        return Some(!returns_value || value_is_tail);
    };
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
/// SCREAMING_CASE name through `constant`, with every arithmetic result held
/// to `range`. Integer literals are not held to it: the caller's range is the
/// narrowest width the owner spells anywhere (#14950), which an unsuffixed
/// `i32` literal legally exceeds, so a literal refused there withholds credit
/// from a reached seam (#16772).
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
        literal_range: None,
        uniform: None,
        widths: None,
        helpers: None,
        operand_width: OperandWidth::Result,
        operand_span: None,
        operand_reads_parameter: false,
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
    for word in masked.split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_')) {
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
    for word in masked.split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_')) {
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
    fold_condition_with_bools(text, environment, None)
}

/// [`fold_condition`] with `bools` binding the `bool` names it reads.
fn fold_condition_with_bools(
    text: &str,
    environment: &BTreeMap<String, i128>,
    bools: Option<&BTreeMap<String, bool>>,
) -> Option<bool> {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let tokens = tokenize(&masked)?;
    let mut parser = Parser {
        tokens: &tokens,
        position: 0,
        environment,
        bools,
        range: None,
        literal_range: None,
        uniform: None,
        widths: None,
        helpers: None,
        operand_width: OperandWidth::Result,
        operand_span: None,
        operand_reads_parameter: false,
    };
    let value = parser.parse_expression()?;
    if parser.position != tokens.len() {
        return None;
    }
    bool_value(value)
}

/// #19793: the immutable `let`s that open an owner's block, as (name,
/// initializer) in order, and a block holding only its returned expression.
/// `None` leaves the block read as before, which stops at a `let`.
///
/// Every value the fold computes is held to the return type's declared range,
/// so a `let` is read only where nothing gives it another integer type: the
/// return type names an integer, an annotation names one of the same range,
/// and the initializer has no `as` cast and no suffixed literal. Any other
/// statement, pattern, `mut`, attribute or rebound parameter refuses.
fn read_let_prefix(
    block: &ast::BlockExpr,
    parameters: &[String],
    fold_range: Option<(i128, i128)>,
) -> Option<(Vec<(String, String)>, ast::BlockExpr)> {
    let range = fold_range?;
    let tail = block.tail_expr()?;
    let mut lets = Vec::new();
    for statement in block.statements() {
        let ast::Stmt::LetStmt(binding) = statement else {
            return None;
        };
        let ast::Pat::IdentPat(ident) = binding.pat()? else {
            return None;
        };
        if ident.pat().is_some()
            || ident.mut_token().is_some()
            || ident.ref_token().is_some()
            || binding.let_else().is_some()
            || binding.ty().is_some_and(|ty| {
                declared_integer_range(&ty.syntax().text().to_string()) != Some(range)
            })
        {
            return None;
        }
        let initializer = binding.initializer()?;
        let holds_cast = initializer
            .syntax()
            .descendants()
            .any(|node| ast::CastExpr::can_cast(node.kind()));
        let text = initializer.syntax().text().to_string();
        if holds_cast
            || has_suffixed_decimal_literal(&crate::analysis::extract::mask_comments_and_strings(
                &text,
            ))
        {
            return None;
        }
        lets.push((ident.name()?.text().to_string(), text));
    }
    if lets.is_empty()
        || block
            .syntax()
            .descendants()
            .any(|node| ast::Attr::can_cast(node.kind()))
        || parameter_is_rebound_or_mutated(block, parameters, None)
    {
        return None;
    }
    let tail = parse_clean_source_file(&format!("fn tail() {{ {} }}", tail.syntax().text()))?
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?
        .body()?;
    Some((lets, tail))
}

/// Fold a `{ .. }` block with `environment` as the parameter bindings and
/// `range` as the return type's declared width or, for a `bool`-valued fold,
/// the parameters' shared operand width (no width when `None`). The
/// production fold calls [`fold_block_with_helpers`]; the fold-plan
/// reference test reads this helper-free form.
#[cfg(test)]
fn fold_block(
    tokens: &[Token],
    environment: &BTreeMap<String, i128>,
    range: Option<(i128, i128)>,
    uniform: Option<(i128, i128)>,
    widths: &BTreeMap<String, (i128, i128)>,
    operand_width: OperandWidth,
) -> Option<Value> {
    fold_block_with_helpers(
        tokens,
        environment,
        range,
        uniform,
        widths,
        operand_width,
        None,
    )
}

/// [`fold_block`] that also evaluates a call to one of `helpers` (#18353).
fn fold_block_with_helpers(
    tokens: &[Token],
    environment: &BTreeMap<String, i128>,
    range: Option<(i128, i128)>,
    uniform: Option<(i128, i128)>,
    widths: &BTreeMap<String, (i128, i128)>,
    operand_width: OperandWidth,
    helpers: Option<&FoldHelpers>,
) -> Option<Value> {
    let mut parser = Parser {
        tokens,
        position: 0,
        environment,
        bools: None,
        range,
        literal_range: range,
        uniform,
        widths: Some(widths),
        helpers,
        operand_width,
        operand_span: None,
        operand_reads_parameter: false,
    };
    let value = parser.parse_block_value()?;
    if parser.position != tokens.len() {
        return None;
    }
    Some(value)
}

#[cfg(test)]
mod tests;

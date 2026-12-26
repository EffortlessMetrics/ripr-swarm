use super::source_utils::{SourceText, line_for_range_start, text_for_range};
use super::suppress_binding::SuppressSpelling;
use super::{
    KnownEqualityLibrary, PythonAssertion, PythonKnownEqualityHelper, PythonOracleShape,
    expr_full_name,
};
use crate::domain::{OracleKind, OracleStrength};
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;
pub(super) mod compound_exit;
mod handler_types;
pub(super) mod stock_receivers;
pub(super) mod taken_exit;
pub(super) mod unittest_list;
mod wildcard;

pub(super) fn collect_assertions_from_statements(
    statements: &[Stmt],
    source: &SourceText<'_>,
    standard_unittest_list: bool,
    almost_receiver: Option<&str>,
) -> Vec<PythonAssertion> {
    let mut out = Vec::new();
    collect_assertions(statements, source, &[], almost_receiver, &mut out);
    if standard_unittest_list
        && let [Stmt::Expr(expr)] = statements
        && let Expr::Call(call) = expr.value.as_ref()
        && unittest_list::literal_call(call)
        && let Some(assertion) = out.first_mut()
    {
        assertion.oracle_kind = OracleKind::ExactValue;
        assertion.oracle_strength = OracleStrength::Strong;
        assertion.oracle_shape = PythonOracleShape::ExactAssertion;
    }
    out
}

fn collect_assertions(
    statements: &[Stmt],
    source: &SourceText<'_>,
    loops: &[String],
    almost_receiver: Option<&str>,
    out: &mut Vec<PythonAssertion>,
) {
    for (index, stmt) in statements.iter().enumerate() {
        match stmt {
            Stmt::Assert(assert_stmt) => {
                out.push(assertion_from_assert(assert_stmt, source, loops));
            }
            Stmt::Expr(expr_stmt) => {
                if let Some(assertion) =
                    assertion_from_expr(expr_stmt.value.as_ref(), source, almost_receiver)
                {
                    out.push(assertion);
                }
            }
            Stmt::If(if_stmt) => {
                // A constant condition makes one arm dead: an assertion there
                // never runs, so it can never fail (#9691).
                let truth = constant_truth(if_stmt.test.as_ref());
                if truth != Some(false) {
                    collect_assertions(&if_stmt.body, source, loops, almost_receiver, out);
                }
                if truth != Some(true) {
                    collect_assertions(&if_stmt.orelse, source, loops, almost_receiver, out);
                }
            }
            Stmt::For(for_stmt) => {
                let inner = loop_names(loops, for_stmt.target.as_ref());
                if !iterates_nothing(for_stmt.iter.as_ref()) {
                    collect_assertions(&for_stmt.body, source, &inner, almost_receiver, out);
                }
                collect_assertions(&for_stmt.orelse, source, loops, almost_receiver, out);
            }
            Stmt::AsyncFor(for_stmt) => {
                let inner = loop_names(loops, for_stmt.target.as_ref());
                if !iterates_nothing(for_stmt.iter.as_ref()) {
                    collect_assertions(&for_stmt.body, source, &inner, almost_receiver, out);
                }
                collect_assertions(&for_stmt.orelse, source, loops, almost_receiver, out);
            }
            Stmt::While(while_stmt) => {
                if constant_truth(while_stmt.test.as_ref()) != Some(false) {
                    collect_assertions(&while_stmt.body, source, loops, almost_receiver, out);
                }
                collect_assertions(&while_stmt.orelse, source, loops, almost_receiver, out);
            }
            Stmt::With(with_stmt) => {
                let after = &statements[index + 1..];
                collect_with_item_assertions(&with_stmt.items, &with_stmt.body, after, source, out);
                collect_with_body_assertions(
                    &with_stmt.items,
                    &with_stmt.body,
                    source,
                    loops,
                    almost_receiver,
                    out,
                );
            }
            Stmt::AsyncWith(with_stmt) => {
                let after = &statements[index + 1..];
                collect_with_item_assertions(&with_stmt.items, &with_stmt.body, after, source, out);
                collect_with_body_assertions(
                    &with_stmt.items,
                    &with_stmt.body,
                    source,
                    loops,
                    almost_receiver,
                    out,
                );
            }
            Stmt::Try(try_stmt) => {
                let first = out.len();
                collect_try_body_assertions(
                    &try_stmt.body,
                    &try_stmt.handlers,
                    source,
                    loops,
                    almost_receiver,
                    out,
                );
                collect_except_handler_assertions(
                    &try_stmt.handlers,
                    source,
                    loops,
                    almost_receiver,
                    out,
                );
                collect_assertions(&try_stmt.orelse, source, loops, almost_receiver, out);
                collect_assertions(&try_stmt.finalbody, source, loops, almost_receiver, out);
                forget_known_equality_helpers(&mut out[first..]);
            }
            Stmt::TryStar(try_stmt) => {
                let first = out.len();
                collect_try_body_assertions(
                    &try_stmt.body,
                    &try_stmt.handlers,
                    source,
                    loops,
                    almost_receiver,
                    out,
                );
                collect_except_handler_assertions(
                    &try_stmt.handlers,
                    source,
                    loops,
                    almost_receiver,
                    out,
                );
                collect_assertions(&try_stmt.orelse, source, loops, almost_receiver, out);
                collect_assertions(&try_stmt.finalbody, source, loops, almost_receiver, out);
                forget_known_equality_helpers(&mut out[first..]);
            }
            Stmt::Match(match_stmt) => {
                let first = out.len();
                for case in &match_stmt.cases {
                    collect_assertions(&case.body, source, loops, almost_receiver, out);
                }
                forget_known_equality_helpers(&mut out[first..]);
            }
            _ => {}
        }
        // Statements after a definite exit never run: an assertion there can
        // never fail, so it earns no credit.
        if statement_exits_test(stmt) {
            break;
        }
    }
}

/// A loop over an empty literal never runs its body.
pub(super) fn iterates_nothing(iter: &Expr) -> bool {
    match iter {
        Expr::List(list) => list.elts.is_empty(),
        Expr::Tuple(tuple) => tuple.elts.is_empty(),
        Expr::Dict(dict) => dict.keys.is_empty(),
        _ => false,
    }
}

/// Whether control cannot continue past `stmt` in its statement list:
/// `return`, `raise`, a bare call that skips, fails or exits the process, or
/// a compound statement that always leaves the test (#20209).
fn statement_exits_test(stmt: &Stmt) -> bool {
    if compound_exit::compound_statement_leaves(stmt) {
        return true;
    }
    match stmt {
        Stmt::Return(_) | Stmt::Raise(_) => true,
        Stmt::Expr(expr) => matches!(
            expr.value.as_ref(),
            Expr::Call(call) if expr_full_name(call.func.as_ref()).is_some_and(|name| matches!(
                name.as_str(),
                "pytest.skip"
                    | "pytest.fail"
                    | "pytest.exit"
                    | "pytest.xfail"
                    | "os._exit"
                    | "sys.exit"
                    | "exit"
                    | "quit"
                    | "self.skipTest"
                    | "self.fail"
            ))
        ),
        _ => false,
    }
}

/// A numpy.testing or assertpy equality helper under a `with`, `try` or
/// `match` may be expected to fail (`with pytest.raises(AssertionError)`) or
/// may not run, so it stays an unclassified helper (#10936).
fn forget_known_equality_helpers(assertions: &mut [PythonAssertion]) {
    for assertion in assertions {
        assertion.known_equality_helper = None;
    }
}

/// `np.testing.assert_array_equal(A, B)`, `assert_equal(A, B)` or
/// `assert_that(A).is_equal_to(B)` as a candidate: the shape only. Whether
/// the callee is numpy's or assertpy's is settled later from the file's
/// imports (`known_equality_helpers.rs`).
fn known_equality_candidate(
    call: &ast::ExprCall,
    source: &SourceText<'_>,
) -> Option<PythonKnownEqualityHelper> {
    let operand = |expr: &Expr| {
        let text = text_for_range(source, expr.range()).trim().to_string();
        match expr {
            Expr::Compare(_)
            | Expr::BoolOp(_)
            | Expr::IfExp(_)
            | Expr::Lambda(_)
            | Expr::NamedExpr(_)
            | Expr::UnaryOp(_)
            | Expr::Starred(_)
            | Expr::Yield(_)
            | Expr::YieldFrom(_)
            | Expr::Await(_) => format!("({text})"),
            _ => text,
        }
    };
    if let Expr::Attribute(method) = call.func.as_ref()
        && method.attr.as_str() == "is_equal_to"
        && let Expr::Call(subject) = method.value.as_ref()
    {
        let callee = plain_dotted_name(subject.func.as_ref())?;
        if callee.rsplit('.').next() != Some("assert_that")
            || subject.args.len() != 1
            || !subject.keywords.is_empty()
            || call.args.len() != 1
            || !call.keywords.is_empty()
            || matches!(subject.args[0], Expr::Starred(_))
            || matches!(call.args[0], Expr::Starred(_))
        {
            return None;
        }
        return Some(PythonKnownEqualityHelper {
            library: KnownEqualityLibrary::Assertpy,
            callee,
            left: operand(&subject.args[0]),
            right: operand(&call.args[0]),
            established: None,
        });
    }
    let callee = plain_dotted_name(call.func.as_ref())?;
    if !matches!(
        callee.rsplit('.').next(),
        Some("assert_array_equal" | "assert_equal")
    ) || call.args.len() != 2
        || call.args.iter().any(|arg| matches!(arg, Expr::Starred(_)))
        || call.keywords.iter().any(|keyword| {
            !keyword
                .arg
                .as_ref()
                .is_some_and(|name| matches!(name.as_str(), "err_msg" | "verbose" | "strict"))
        })
    {
        return None;
    }
    Some(PythonKnownEqualityHelper {
        library: KnownEqualityLibrary::NumpyTesting,
        callee,
        left: operand(&call.args[0]),
        right: operand(&call.args[1]),
        established: None,
    })
}

/// A dotted name made only of names and attribute accesses.
pub(super) fn plain_dotted_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => plain_dotted_name(attribute.value.as_ref())
            .map(|prefix| format!("{prefix}.{}", attribute.attr)),
        _ => None,
    }
}

/// The truth of a literal condition (`if False:`, `while 0:`), when it is one.
pub(super) fn constant_truth(expr: &Expr) -> Option<bool> {
    let Expr::Constant(constant) = expr else {
        return None;
    };
    match &constant.value {
        ast::Constant::Bool(value) => Some(*value),
        ast::Constant::None => Some(false),
        ast::Constant::Int(value) => Some(value.to_string() != "0"),
        ast::Constant::Str(value) => Some(!value.is_empty()),
        _ => None,
    }
}

/// Rule 23: only the first matching handler decides whether the try body's
/// assertion failure is swallowed. An unknown type cannot be skipped (#14885).
fn handlers_swallow_assertion_errors(
    handlers: &[ast::ExceptHandler],
    source: &SourceText<'_>,
) -> Option<bool> {
    for ast::ExceptHandler::ExceptHandler(handler) in handlers {
        let catches = match handler.type_.as_deref() {
            None => true,
            Some(kind) => handler_types::catches(kind, source)?,
        };
        if catches {
            return Some(!statements_fail_again(&handler.body));
        }
    }
    Some(false)
}

fn collect_try_body_assertions(
    body: &[Stmt],
    handlers: &[ast::ExceptHandler],
    source: &SourceText<'_>,
    loops: &[String],
    almost_receiver: Option<&str>,
    out: &mut Vec<PythonAssertion>,
) {
    let swallowed = handlers_swallow_assertion_errors(handlers, source);
    if swallowed == Some(true) {
        return;
    }
    let first = out.len();
    collect_assertions(body, source, loops, almost_receiver, out);
    if swallowed.is_none() {
        // Retain assertion-like evidence without claiming either a gap or a
        // discriminator. Reuse the opaque-oracle path, also used for replaced
        // unittest oracles; do not let later specialized reads restore credit.
        make_assertions_unknown(&mut out[first..]);
    }
}

fn make_assertions_unknown(assertions: &mut [PythonAssertion]) {
    for assertion in assertions {
        assertion.oracle_kind = OracleKind::Unknown;
        assertion.oracle_strength = OracleStrength::Unknown;
        assertion.oracle_shape = PythonOracleShape::UnknownCustomHelper;
        assertion.bare_bool_call = None;
        assertion.known_equality_helper = None;
        assertion.owner_exact_callee = None;
        assertion.exception_message_membership = None;
    }
}

/// What a `with` body's assertions are worth, from the items' context managers
/// (#17971). Ordered weakest first so the strictest item decides.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum WithBodyCredit {
    /// `suppress(AssertionError)`, `raises(AssertionError)` or a base class: a
    /// failing assertion is swallowed or required, so the body observes nothing.
    Swallowed,
    /// The caught type is not a bounded name: neither a gap nor a discriminator.
    Unknown,
    /// `raises(OtherError)`: statements after the first one that can raise
    /// never run, so only that prefix is read.
    UntilFirstRaise,
    /// Any other context manager does not swallow an assertion failure.
    Full,
}

fn with_item_credit(item: &ast::WithItem, source: &SourceText<'_>) -> WithBodyCredit {
    let Expr::Call(call) = &item.context_expr else {
        // `cm = suppress(AssertionError)` then `with cm:` swallows too.
        return match expr_full_name(&item.context_expr)
            .map(|name| source.suppress_bindings().resolve(&name))
        {
            Some(SuppressSpelling::Suppress | SuppressSpelling::Unresolved) => {
                WithBodyCredit::Unknown
            }
            _ => WithBodyCredit::Full,
        };
    };
    let Some(name) = expr_full_name(call.func.as_ref()) else {
        return WithBodyCredit::Full;
    };
    // The binding decides, not the spelling: `nullcontext as suppress` lets a
    // failure out, and `suppress as quiet` swallows it (#17971 review).
    let is_suppress = match source.suppress_bindings().resolve(&name) {
        SuppressSpelling::Suppress => true,
        SuppressSpelling::Unresolved => return WithBodyCredit::Unknown,
        SuppressSpelling::NotSuppress => false,
    };
    let is_raises = name == "pytest.raises"
        || name == "raises"
        || is_unittest_receiver(&name, "assertRaises")
        || is_unittest_receiver(&name, "assertRaisesRegex");
    if !is_suppress && !is_raises {
        return WithBodyCredit::Full;
    }
    let kinds: Vec<&Expr> = if is_suppress {
        call.args.iter().collect()
    } else {
        call.args
            .first()
            .or_else(|| keyword_value(call, "expected_exception"))
            .into_iter()
            .collect()
    };
    if (kinds.is_empty() && is_raises) || kinds.iter().any(|kind| matches!(kind, Expr::Starred(_)))
    {
        return WithBodyCredit::Unknown;
    }
    if is_suppress && kinds.is_empty() {
        return WithBodyCredit::Full;
    }
    // A suppressed or expected raise leaves the block, so nothing after the
    // first statement that can raise runs (#17971).
    let mut credit = WithBodyCredit::UntilFirstRaise;
    for kind in kinds {
        match handler_types::catches(kind, source) {
            Some(true) => return WithBodyCredit::Swallowed,
            Some(false) => {}
            None => credit = credit.min(WithBodyCredit::Unknown),
        }
    }
    credit
}

/// A statement that cannot raise: `pass`, or binding a literal to plain names.
/// A subscript or attribute target (`d[5] = 1`) and a name value (`x = y`) can
/// raise, so neither counts.
fn statement_cannot_raise(stmt: &Stmt) -> bool {
    let literal = |value: &Expr| matches!(value, Expr::Constant(_));
    match stmt {
        Stmt::Pass(_) => true,
        Stmt::Assign(assign) => {
            assign
                .targets
                .iter()
                .all(|target| matches!(target, Expr::Name(_)))
                && literal(assign.value.as_ref())
        }
        Stmt::AnnAssign(assign) => {
            matches!(assign.target.as_ref(), Expr::Name(_))
                && assign.value.as_deref().is_some_and(literal)
        }
        _ => false,
    }
}

/// A statement whose body runs further statements. When one of these is the
/// first that can raise, which of its nested statements run before the raise
/// is unknown, so none of its assertions are read.
fn statement_is_compound(stmt: &Stmt) -> bool {
    matches!(
        stmt,
        Stmt::If(_)
            | Stmt::For(_)
            | Stmt::AsyncFor(_)
            | Stmt::While(_)
            | Stmt::Try(_)
            | Stmt::TryStar(_)
            | Stmt::With(_)
            | Stmt::AsyncWith(_)
            | Stmt::Match(_)
            | Stmt::FunctionDef(_)
            | Stmt::AsyncFunctionDef(_)
            | Stmt::ClassDef(_)
    )
}

fn collect_with_body_assertions(
    items: &[ast::WithItem],
    body: &[Stmt],
    source: &SourceText<'_>,
    loops: &[String],
    almost_receiver: Option<&str>,
    out: &mut Vec<PythonAssertion>,
) {
    let credit = items
        .iter()
        .map(|item| with_item_credit(item, source))
        .min()
        .unwrap_or(WithBodyCredit::Full);
    let body = match credit {
        WithBodyCredit::Swallowed => return,
        WithBodyCredit::UntilFirstRaise => {
            let end = body
                .iter()
                .position(|stmt| !statement_cannot_raise(stmt))
                .map_or(body.len(), |at| {
                    if statement_is_compound(&body[at]) {
                        at
                    } else {
                        at + 1
                    }
                });
            &body[..end]
        }
        WithBodyCredit::Unknown | WithBodyCredit::Full => body,
    };
    let first = out.len();
    collect_assertions(body, source, loops, almost_receiver, out);
    forget_known_equality_helpers(&mut out[first..]);
    if credit == WithBodyCredit::Unknown {
        make_assertions_unknown(&mut out[first..]);
    }
}

fn statements_fail_again(statements: &[Stmt]) -> bool {
    statements.iter().any(|stmt| match stmt {
        Stmt::Raise(_) | Stmt::Assert(_) => true,
        Stmt::Expr(expr) => matches!(
            expr.value.as_ref(),
            Expr::Call(call) if expr_full_name(call.func.as_ref())
                .is_some_and(|name| {
                    // `pytest.fail`, `self.fail` and the unittest `assert*`
                    // methods all fail the test again.
                    let last = name.rsplit('.').next().unwrap_or_default();
                    last == "fail" || (last.starts_with("assert") && name.contains('.'))
                })
        ),
        Stmt::If(inner) => {
            statements_fail_again(&inner.body) || statements_fail_again(&inner.orelse)
        }
        Stmt::For(inner) => {
            statements_fail_again(&inner.body) || statements_fail_again(&inner.orelse)
        }
        Stmt::While(inner) => {
            statements_fail_again(&inner.body) || statements_fail_again(&inner.orelse)
        }
        Stmt::With(inner) => statements_fail_again(&inner.body),
        Stmt::Try(inner) => {
            statements_fail_again(&inner.body)
                || statements_fail_again(&inner.orelse)
                || statements_fail_again(&inner.finalbody)
        }
        _ => false,
    })
}

fn collect_with_item_assertions(
    items: &[ast::WithItem],
    body: &[Stmt],
    after: &[Stmt],
    source: &SourceText<'_>,
    out: &mut Vec<PythonAssertion>,
) {
    for item in items {
        if let Some(mut assertion) = assertion_from_expr(&item.context_expr, source, None) {
            assertion.exception_with_items = Some(items.len());
            // An exception assertion compares no operand: what it observes is
            // the call its `with` body makes (RIPR-SPEC-0238 rule 4), so the
            // gates read the item together with that body.
            if assertion.oracle_shape == PythonOracleShape::ExceptionAssertion
                && let (Some(first), Some(last)) = (body.first(), body.last())
            {
                let body_range = TextRange::new(first.range().start(), last.range().end());
                assertion.gate_text = format!(
                    "{}\n{}",
                    assertion.gate_text,
                    text_for_range(source, body_range).trim()
                );
                // Record where the body ends before the rule 14 comparison is
                // appended, so a column-zero comment or continuation inside the
                // body is not mistaken for the comparison (#14754 review).
                assertion.exception_body_end = Some(assertion.gate_text.len());
                // Rule 14: the raised error compared by value after the `with`
                // pins it; the comparison joins the item's gate text.
                if let Some(comparison) = bound_exception_comparison(item, after, source) {
                    assertion.oracle_kind = OracleKind::ExactErrorVariant;
                    assertion.oracle_strength = OracleStrength::Strong;
                    assertion.gate_text = format!("{}\n{comparison}", assertion.gate_text);
                } else if let Some((comparison, members)) =
                    bound_exception_membership(item, after, source)
                {
                    assertion.exception_message_membership = Some(members);
                    assertion.gate_text = format!("{}\n{comparison}", assertion.gate_text);
                }
            }
            out.push(assertion);
        }
    }
}

/// True when `full_name` is `self.<method>`, `cls.<method>`, or `super().<method>`.
fn is_unittest_receiver(full_name: &str, method: &str) -> bool {
    let suffix = format!(".{method}");
    full_name
        .strip_suffix(&suffix)
        .is_some_and(|receiver| matches!(receiver, "self" | "cls" | "super"))
}

/// Resolve the instance before recognizing TestCase's bound method. A class
/// received by a classmethod leaves the same function unbound (#7567).
fn bound_almost_receiver(call: &ast::ExprCall, instance: Option<&str>) -> bool {
    let (Some(instance), Expr::Attribute(attribute)) = (instance, call.func.as_ref()) else {
        return false;
    };
    match attribute.value.as_ref() {
        Expr::Name(name) => name.id.as_str() == instance,
        Expr::Call(parent) => {
            matches!(parent.func.as_ref(), Expr::Name(name) if name.id.as_str() == "super")
                && parent.args.is_empty()
                && parent.keywords.is_empty()
        }
        _ => false,
    }
}

/// RIPR-SPEC-0238 rule 14: the text of the first statement after a
/// `raises(...) as N` / `assertRaises(...) as N` item that compares a
/// value-preserving read of the raised error with `==`, when nothing in
/// between rebinds or mutates `N`. The read may be kept in a local first
/// (`message = str(N.value)` then `assert message == "text"`, #20586).
fn bound_exception_comparison(
    item: &ast::WithItem,
    after: &[Stmt],
    source: &SourceText<'_>,
) -> Option<String> {
    let Some(Expr::Name(bound)) = item.optional_vars.as_deref() else {
        return None;
    };
    let bound = bound.id.as_str();
    let Expr::Call(call) = &item.context_expr else {
        return None;
    };
    let name = expr_full_name(call.func.as_ref())?;
    let field = if is_unittest_receiver(&name, "assertRaises")
        || is_unittest_receiver(&name, "assertRaisesRegex")
    {
        "exception"
    } else if name == "pytest.raises" || name == "raises" {
        "value"
    } else {
        return None;
    };
    let mut reads = ErrorReads {
        bound,
        field,
        locals: Vec::new(),
        only_reads: true,
        produced: Vec::new(),
    };
    for stmt in after {
        if ends_test_early(stmt) || rebinds_text_builtin(stmt) {
            return None;
        }
        let local = error_local(stmt, bound, field, source);
        reads.only_reads &= local.is_some() || only_compares(stmt);
        match scan_rule14_equality(stmt, &reads, source) {
            Rule14Scan::Found(text) => return Some(text),
            Rule14Scan::Invalidate => return None,
            Rule14Scan::Miss => {}
        }
        if let Stmt::Assign(assign) = stmt
            && let [Expr::Name(target)] = assign.targets.as_slice()
            && may_follow_the_error(&assign.value, field)
        {
            reads.produced.push(target.id.as_str());
        }
        if let Some(local) = local {
            reads.locals.retain(|known| known.name != local.name);
            reads.locals.push(local);
        } else if reads.touched_by(stmt, source) {
            return None;
        }
    }
    None
}

/// RIPR-SPEC-0238 rule 14 (amended #17436): the text of the first statement
/// after a bound exception item that checks membership of a value-preserving
/// read of the raised error in a literal tuple, list or set of string
/// literals, when nothing in between rebinds or mutates the bound name.
fn bound_exception_membership(
    item: &ast::WithItem,
    after: &[Stmt],
    source: &SourceText<'_>,
) -> Option<(String, Vec<String>)> {
    let Some(Expr::Name(bound)) = item.optional_vars.as_deref() else {
        return None;
    };
    let bound = bound.id.as_str();
    let Expr::Call(call) = &item.context_expr else {
        return None;
    };
    let name = expr_full_name(call.func.as_ref())?;
    let field = if is_unittest_receiver(&name, "assertRaises")
        || is_unittest_receiver(&name, "assertRaisesRegex")
    {
        "exception"
    } else if name == "pytest.raises" || name == "raises" {
        "value"
    } else {
        return None;
    };
    for stmt in after {
        match scan_rule14_membership(stmt, bound, field, source) {
            Rule14Scan::Found(membership) => return Some(membership),
            Rule14Scan::Invalidate => return None,
            Rule14Scan::Miss => {}
        }
        if statement_touches_name(stmt, bound, source) {
            return None;
        }
    }
    None
}

enum Rule14Scan<T> {
    Found(T),
    /// An `and` conjunct before the pin rebinds or mutates the bound name.
    Invalidate,
    Miss,
}

fn flatten_and_conjuncts<'a>(expr: &'a Expr, out: &mut Vec<&'a Expr>) {
    match expr {
        Expr::BoolOp(bool_op) if bool_op.op == ast::BoolOp::And => {
            for value in &bool_op.values {
                flatten_and_conjuncts(value, out);
            }
        }
        _ => out.push(expr),
    }
}

fn membership_operands_expr(expr: &Expr) -> Option<(&Expr, &Expr)> {
    match expr {
        Expr::Compare(compare)
            if compare.ops.len() == 1 && matches!(compare.ops[0], ast::CmpOp::In) =>
        {
            Some((compare.left.as_ref(), compare.comparators.first()?))
        }
        Expr::Call(call)
            if expr_full_name(call.func.as_ref())
                .is_some_and(|name| is_unittest_receiver(&name, "assertIn")) =>
        {
            compared_operands(call)
        }
        _ => None,
    }
}

fn equality_operands_expr(expr: &Expr) -> Option<(&Expr, &Expr)> {
    match expr {
        Expr::Compare(compare)
            if compare.ops.len() == 1 && matches!(compare.ops[0], ast::CmpOp::Eq) =>
        {
            Some((compare.left.as_ref(), compare.comparators.first()?))
        }
        Expr::Call(call)
            if expr_full_name(call.func.as_ref())
                .is_some_and(|name| name.rsplit('.').next() == Some("assertEqual")) =>
        {
            compared_operands(call)
        }
        _ => None,
    }
}

fn scan_rule14_equality(
    stmt: &Stmt,
    reads: &ErrorReads<'_>,
    source: &SourceText<'_>,
) -> Rule14Scan<String> {
    if let Stmt::Assert(assert_stmt) = stmt
        && let Expr::BoolOp(bool_op) = assert_stmt.test.as_ref()
        && bool_op.op == ast::BoolOp::And
        && reads.touched_by(stmt, source)
    {
        let mut conjuncts = Vec::new();
        flatten_and_conjuncts(assert_stmt.test.as_ref(), &mut conjuncts);
        for conjunct in conjuncts {
            if reads.names().any(|name| calls_into(conjunct, name)) {
                return Rule14Scan::Invalidate;
            }
            if let Some((left, right)) = equality_operands_expr(conjunct)
                && let Some(text) = reads.pinned_text(left, right, source)
            {
                return Rule14Scan::Found(text);
            }
        }
        return Rule14Scan::Miss;
    }
    required_equalities(stmt)
        .into_iter()
        .find_map(|(left, right)| reads.pinned_text(left, right, source))
        .map_or(Rule14Scan::Miss, Rule14Scan::Found)
}

fn scan_rule14_membership(
    stmt: &Stmt,
    bound: &str,
    field: &str,
    source: &SourceText<'_>,
) -> Rule14Scan<(String, Vec<String>)> {
    if let Stmt::Assert(assert_stmt) = stmt
        && let Expr::BoolOp(bool_op) = assert_stmt.test.as_ref()
        && bool_op.op == ast::BoolOp::And
        && statement_touches_name(stmt, bound, source)
    {
        let mut conjuncts = Vec::new();
        flatten_and_conjuncts(assert_stmt.test.as_ref(), &mut conjuncts);
        for conjunct in conjuncts {
            if calls_into(conjunct, bound) {
                return Rule14Scan::Invalidate;
            }
            if let Some((needle, container)) = membership_operands_expr(conjunct) {
                let pins = reads_raised_error(needle, bound, field)
                    && !mentions_name(source, container, bound);
                if pins && let Some(members) = literal_string_container(container) {
                    let comparison = membership_comparison_text(stmt, needle, container, source);
                    return Rule14Scan::Found((comparison, members));
                }
            }
        }
        return Rule14Scan::Miss;
    }
    for (needle, container) in required_memberships(stmt) {
        let pins =
            reads_raised_error(needle, bound, field) && !mentions_name(source, container, bound);
        if pins && let Some(members) = literal_string_container(container) {
            let comparison = membership_comparison_text(stmt, needle, container, source);
            return Rule14Scan::Found((comparison, members));
        }
    }
    Rule14Scan::Miss
}

fn membership_comparison_text(
    stmt: &Stmt,
    needle: &Expr,
    container: &Expr,
    source: &SourceText<'_>,
) -> String {
    match stmt {
        Stmt::Expr(_) => text_for_range(source, stmt.range()).trim().to_string(),
        _ => format!(
            "assert {} in {}",
            text_for_range(source, needle.range()).trim(),
            text_for_range(source, container.range()).trim()
        ),
    }
}

/// Every membership a passing `stmt` requires: `assert N in (...)`, or
/// `self.assertIn(N, (...))`.
fn required_memberships(stmt: &Stmt) -> Vec<(&Expr, &Expr)> {
    fn conjuncts<'a>(test: &'a Expr, out: &mut Vec<(&'a Expr, &'a Expr)>) {
        match test {
            Expr::BoolOp(bool_op) if bool_op.op == ast::BoolOp::And => {
                for value in &bool_op.values {
                    conjuncts(value, out);
                }
            }
            Expr::Compare(compare)
                if compare.ops.len() == 1 && matches!(compare.ops[0], ast::CmpOp::In) =>
            {
                if let Some(right) = compare.comparators.first() {
                    out.push((compare.left.as_ref(), right));
                }
            }
            _ => {}
        }
    }
    match stmt {
        Stmt::Assert(assert_stmt) if matches!(assert_stmt.test.as_ref(), Expr::BoolOp(_)) => {
            let mut out = Vec::new();
            conjuncts(assert_stmt.test.as_ref(), &mut out);
            out
        }
        _ => membership_operands(stmt).into_iter().collect(),
    }
}

/// The needle and container of `assert N in C` or `self.assertIn(N, C)`.
fn membership_operands(stmt: &Stmt) -> Option<(&Expr, &Expr)> {
    match stmt {
        Stmt::Assert(assert_stmt) => match assert_stmt.test.as_ref() {
            Expr::Compare(compare)
                if compare.ops.len() == 1 && matches!(compare.ops[0], ast::CmpOp::In) =>
            {
                Some((compare.left.as_ref(), compare.comparators.first()?))
            }
            _ => None,
        },
        Stmt::Expr(expr_stmt) => match expr_stmt.value.as_ref() {
            Expr::Call(call)
                if expr_full_name(call.func.as_ref())
                    .is_some_and(|name| is_unittest_receiver(&name, "assertIn")) =>
            {
                compared_operands(call)
            }
            _ => None,
        },
        _ => None,
    }
}

/// A tuple, list or set display whose every element is a string literal.
fn literal_string_container(expr: &Expr) -> Option<Vec<String>> {
    let elements = match expr {
        Expr::Tuple(tuple) => &tuple.elts,
        Expr::List(list) => &list.elts,
        Expr::Set(set) => &set.elts,
        _ => return None,
    };
    if elements.is_empty() {
        return None;
    }
    let mut members = Vec::with_capacity(elements.len());
    for element in elements {
        let Expr::Constant(ast::ExprConstant {
            value: ast::Constant::Str(text),
            ..
        }) = element
        else {
            return None;
        };
        members.push(text.clone());
    }
    Some(members)
}

/// Whether an expected value may change together with the raised error
/// (#20586): it reads another caught error (`str(other.value)`), or calls a
/// plain function, which may call the owner again. A class, a method such as
/// `.format(...)` and a pure builtin only build the expected text.
fn may_follow_the_error(expr: &Expr, field: &str) -> bool {
    let lower = |name: &str| !name.starts_with(|ch: char| ch.is_ascii_uppercase());
    let mut follows = false;
    super::module_constants::walk_expr(expr, &mut |expr| {
        follows |= match expr {
            Expr::Call(call) => matches!(call.func.as_ref(), Expr::Name(callee)
                if lower(callee.id.as_str()) && !PURE_BUILTINS.contains(&callee.id.as_str())),
            Expr::Attribute(attribute) => {
                attribute.attr.as_str() == field
                    && matches!(attribute.value.as_ref(), Expr::Name(name) if lower(name.id.as_str()))
            }
            _ => false,
        };
    });
    follows
}

/// Builtins that compute a value from their arguments alone, and gettext's
/// usual name.
const PURE_BUILTINS: &[&str] = &[
    "_", "bool", "dict", "float", "int", "len", "list", "repr", "sorted", "str", "tuple", "type",
];

/// `pytest.skip(...)`, `pytest.xfail(...)`, `self.skipTest(...)`: the
/// statements after it never run, and the test does not fail.
fn ends_test_early(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Return(_) => true,
        Stmt::Expr(expr_stmt) => matches!(expr_stmt.value.as_ref(), Expr::Call(call)
        if expr_full_name(call.func.as_ref()).is_some_and(|name| {
            matches!(
                name.as_str(),
                "pytest.skip" | "pytest.xfail" | "pytest.exit" | "skip" | "xfail"
            ) || name == "self.skipTest"
        })),
        _ => false,
    }
}

/// `str = ...` or `repr = ...`: the read of the error is no longer Python's.
fn rebinds_text_builtin(stmt: &Stmt) -> bool {
    matches!(stmt, Stmt::Assign(assign) if assign.targets.iter().any(|target| {
        target_rooted_at(target, "str") || target_rooted_at(target, "repr")
    }))
}

/// A local that holds a value-preserving read of the raised error.
struct ErrorLocal<'a> {
    name: &'a str,
    /// The read it holds: `str(N.value)`.
    read: String,
    /// Whether it holds the error itself, so `str(name)` reads it too.
    is_error: bool,
}

/// What the statements after a `raises(...) as N` item may read of the error.
struct ErrorReads<'a> {
    /// `N`.
    bound: &'a str,
    /// `value` or `exception`.
    field: &'a str,
    locals: Vec<ErrorLocal<'a>>,
    /// A local is read only while nothing else has run since the `with`.
    only_reads: bool,
    /// Names that hold a value the code under test may have produced again.
    produced: Vec<&'a str>,
}

impl ErrorReads<'_> {
    fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.bound).chain(self.locals.iter().map(|local| local.name))
    }

    fn touched_by(&self, stmt: &Stmt, source: &SourceText<'_>) -> bool {
        self.names()
            .any(|name| statement_touches_name(stmt, name, source))
    }

    /// The comparison of `left` with `right`, when one of them reads the error
    /// and the other does not. Two reads can be equal for any message
    /// (`str(e.value) == str(e.value.args[0])`), as a tautology is (rule 1).
    fn pinned_text(&self, left: &Expr, right: &Expr, source: &SourceText<'_>) -> Option<String> {
        if pins_no_value(source, left, right) {
            return None;
        }
        let pinned = |read: &Expr, other: &Expr| {
            if reads_raised_error(read, self.bound, self.field) {
                let independent = !self
                    .names()
                    .chain(self.produced.iter().copied())
                    .any(|name| mentions_name(source, other, name))
                    && !may_follow_the_error(other, self.field);
                return independent
                    .then(|| text_for_range(source, read.range()).trim().to_string());
            }
            (self.only_reads && is_literal_value(other))
                .then(|| {
                    self.locals
                        .iter()
                        .find_map(|local| local.read_by(read, source))
                })
                .flatten()
        };
        // The failure message observes nothing (rule 4).
        let plain = |expr: &Expr| text_for_range(source, expr.range()).trim().to_string();
        pinned(left, right)
            .map(|read| format!("assert {read} == {}", plain(right)))
            .or_else(|| pinned(right, left).map(|read| format!("assert {} == {read}", plain(left))))
    }
}

/// `name = str(N.value)`, or another read [`reads_raised_error`] accepts.
fn error_local<'a>(
    stmt: &'a Stmt,
    bound: &str,
    field: &str,
    source: &SourceText<'_>,
) -> Option<ErrorLocal<'a>> {
    let Stmt::Assign(assign) = stmt else {
        return None;
    };
    let [Expr::Name(target)] = assign.targets.as_slice() else {
        return None;
    };
    let name = target.id.as_str();
    (name != bound && reads_raised_error(&assign.value, bound, field)).then(|| ErrorLocal {
        name,
        read: text_for_range(source, assign.value.range())
            .trim()
            .to_string(),
        is_error: matches!(assign.value.as_ref(), Expr::Attribute(attribute)
            if attribute.attr.as_str() == field),
    })
}

impl ErrorLocal<'_> {
    /// The text of `expr` as a read of the raised error, with the local
    /// replaced by the read it holds.
    fn read_by(&self, expr: &Expr, source: &SourceText<'_>) -> Option<String> {
        let is_local =
            |expr: &Expr| matches!(expr, Expr::Name(name) if name.id.as_str() == self.name);
        if is_local(expr) {
            return Some(self.read.clone());
        }
        if !self.is_error || !reads_error(expr, &is_local) {
            return None;
        }
        // `str(name)`, `name.args` or `name.args[0]`.
        match expr {
            Expr::Call(call) => {
                let function = expr_full_name(call.func.as_ref())?;
                Some(format!("{function}({})", self.read))
            }
            _ => {
                let text = text_for_range(source, expr.range());
                let rest = text.trim().strip_prefix(self.name)?;
                Some(format!("{}{rest}", self.read))
            }
        }
    }
}

/// An `assert` or `self.assertX(...)` that calls nothing but pure builtins, so
/// it can only pass or fail the test.
fn only_compares(stmt: &Stmt) -> bool {
    let pure = |expr: &Expr| {
        let mut pure = true;
        super::module_constants::walk_expr(expr, &mut |expr| {
            pure &= match expr {
                Expr::Call(call) => matches!(call.func.as_ref(), Expr::Name(callee)
                    if matches!(callee.id.as_str(), "str" | "repr" | "len" | "type" | "isinstance")),
                Expr::NamedExpr(_) | Expr::Await(_) | Expr::Yield(_) | Expr::YieldFrom(_) => false,
                _ => true,
            };
        });
        pure
    };
    match stmt {
        Stmt::Assert(assert_stmt) => pure(assert_stmt.test.as_ref()),
        Stmt::Expr(expr_stmt) => matches!(expr_stmt.value.as_ref(), Expr::Call(call)
            if expr_full_name(call.func.as_ref())
                .is_some_and(|name| name.starts_with("self.assert"))
                && call.args.iter().all(pure)
                && call.keywords.iter().all(|keyword| pure(&keyword.value))),
        _ => false,
    }
}

/// A constant, or a tuple or list of constants.
fn is_literal_value(expr: &Expr) -> bool {
    match expr {
        Expr::Constant(_) => true,
        Expr::Tuple(tuple) => tuple.elts.iter().all(is_literal_value),
        Expr::List(list) => list.elts.iter().all(is_literal_value),
        _ => false,
    }
}

/// Every equality a passing `stmt` requires: the one `assert A == B` or
/// `self.assertEqual(A, B)` states, or each `==` conjunct of a positive `and`
/// chain (`assert len(e.value.args) == 1 and str(e.value) == "text"`, #15646).
/// `or`, `not` and a comparison inside either require nothing.
fn required_equalities(stmt: &Stmt) -> Vec<(&Expr, &Expr)> {
    fn conjuncts<'a>(test: &'a Expr, out: &mut Vec<(&'a Expr, &'a Expr)>) {
        match test {
            Expr::BoolOp(bool_op) if bool_op.op == ast::BoolOp::And => {
                for value in &bool_op.values {
                    conjuncts(value, out);
                }
            }
            Expr::Compare(compare)
                if compare.ops.len() == 1 && matches!(compare.ops[0], ast::CmpOp::Eq) =>
            {
                if let Some(right) = compare.comparators.first() {
                    out.push((compare.left.as_ref(), right));
                }
            }
            _ => {}
        }
    }
    match stmt {
        Stmt::Assert(assert_stmt) if matches!(assert_stmt.test.as_ref(), Expr::BoolOp(_)) => {
            let mut out = Vec::new();
            conjuncts(assert_stmt.test.as_ref(), &mut out);
            out
        }
        _ => equality_operands(stmt).into_iter().collect(),
    }
}

/// The two operands of `assert A == B` or `self.assertEqual(A, B)`.
fn equality_operands(stmt: &Stmt) -> Option<(&Expr, &Expr)> {
    match stmt {
        Stmt::Assert(assert_stmt) => match assert_stmt.test.as_ref() {
            Expr::Compare(compare)
                if compare.ops.len() == 1 && matches!(compare.ops[0], ast::CmpOp::Eq) =>
            {
                Some((compare.left.as_ref(), compare.comparators.first()?))
            }
            _ => None,
        },
        Stmt::Expr(expr_stmt) => match expr_stmt.value.as_ref() {
            Expr::Call(call)
                if expr_full_name(call.func.as_ref())
                    .is_some_and(|name| name.rsplit('.').next() == Some("assertEqual")) =>
            {
                compared_operands(call)
            }
            _ => None,
        },
        _ => None,
    }
}

/// `N.value` (or `N.exception`) alone, as `str(...)` or `repr(...)` of it, or
/// its `.args` or a literal index of `.args`.
fn reads_raised_error(expr: &Expr, bound: &str, field: &str) -> bool {
    reads_error(expr, &|expr| {
        matches!(expr, Expr::Attribute(attribute)
            if attribute.attr.as_str() == field
                && matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == bound))
    })
}

/// One of those reads of the expression `is_error` accepts.
fn reads_error(expr: &Expr, is_error: &dyn Fn(&Expr) -> bool) -> bool {
    let is_args = |expr: &Expr| {
        matches!(expr, Expr::Attribute(attribute)
            if attribute.attr.as_str() == "args" && is_error(attribute.value.as_ref()))
    };
    match expr {
        Expr::Call(call) => {
            matches!(call.func.as_ref(), Expr::Name(name) if matches!(name.id.as_str(), "str" | "repr"))
                && call.keywords.is_empty()
                && call.args.len() == 1
                && is_error(&call.args[0])
        }
        Expr::Subscript(subscript) => {
            is_args(subscript.value.as_ref())
                && matches!(
                    subscript.slice.as_ref(),
                    Expr::Constant(ast::ExprConstant {
                        value: ast::Constant::Int(_),
                        ..
                    })
                )
        }
        _ => is_error(expr) || is_args(expr),
    }
}

/// Whether a statement assigns `name`, or an attribute or subscript reached
/// through it (directly or inside a tuple, list or starred target, or by a
/// walrus), or calls a method on it or on such an attribute, or passes it to
/// a call (`setattr(exc.value, ...)`).
fn statement_touches_name(stmt: &Stmt, name: &str, source: &SourceText<'_>) -> bool {
    if text_for_range(source, stmt.range()).contains(":=") {
        return true;
    }
    let rooted = |expr: &Expr| target_rooted_at(expr, name);
    // An assigned value that reads the error can alias it
    // (`msg = str(N.value)` then `assert str(N.value) == msg`).
    let reads = |value: &Expr| mentions_name(source, value, name);
    match stmt {
        Stmt::Assign(assign) => assign.targets.iter().any(rooted) || reads(&assign.value),
        Stmt::AugAssign(assign) => rooted(&assign.target) || reads(&assign.value),
        Stmt::AnnAssign(assign) => {
            rooted(&assign.target) || assign.value.as_deref().is_some_and(reads)
        }
        Stmt::Delete(delete) => delete.targets.iter().any(rooted),
        Stmt::Expr(expr_stmt) => calls_into(expr_stmt.value.as_ref(), name),
        Stmt::Assert(assert_stmt) => calls_into(assert_stmt.test.as_ref(), name),
        Stmt::Pass(_) => false,
        // A nested block may rebind the name in a way the scan does not follow.
        _ => true,
    }
}

fn target_rooted_at(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Tuple(tuple) => tuple.elts.iter().any(|elt| target_rooted_at(elt, name)),
        Expr::List(list) => list.elts.iter().any(|elt| target_rooted_at(elt, name)),
        Expr::Starred(starred) => target_rooted_at(starred.value.as_ref(), name),
        _ => expr_root_name(expr) == Some(name),
    }
}

/// Whether `expr` holds a method call on `name` (or on an attribute reached
/// through it), or a call other than a pure read (`str`, `repr`, `len`,
/// `type`, `isinstance`) passed such a value. Reads
/// through the expression shapes an `assert` usually holds; anything else
/// counts as touching, which only withholds credit.
fn calls_into(expr: &Expr, name: &str) -> bool {
    let recurse = |expr: &Expr| calls_into(expr, name);
    match expr {
        Expr::Call(call) => {
            matches!(call.func.as_ref(), Expr::Attribute(attribute)
                if expr_root_name(attribute.value.as_ref()) == Some(name))
                || (!matches!(call.func.as_ref(), Expr::Name(callee)
                        if matches!(callee.id.as_str(), "str" | "repr" | "len" | "type" | "isinstance"))
                    && call
                        .args
                        .iter()
                        .chain(call.keywords.iter().map(|keyword| &keyword.value))
                        .any(|argument| expr_root_name(argument) == Some(name)))
                || recurse(call.func.as_ref())
                || call.args.iter().any(recurse)
                || call.keywords.iter().any(|keyword| recurse(&keyword.value))
        }
        Expr::Compare(compare) => {
            recurse(compare.left.as_ref()) || compare.comparators.iter().any(recurse)
        }
        Expr::BoolOp(bool_op) => bool_op.values.iter().any(recurse),
        Expr::UnaryOp(unary) => recurse(unary.operand.as_ref()),
        Expr::BinOp(bin_op) => recurse(bin_op.left.as_ref()) || recurse(bin_op.right.as_ref()),
        Expr::Attribute(attribute) => recurse(attribute.value.as_ref()),
        Expr::Subscript(subscript) => {
            recurse(subscript.value.as_ref()) || recurse(subscript.slice.as_ref())
        }
        Expr::Tuple(tuple) => tuple.elts.iter().any(recurse),
        Expr::List(list) => list.elts.iter().any(recurse),
        Expr::Set(set) => set.elts.iter().any(recurse),
        Expr::Name(_) | Expr::Constant(_) => false,
        _ => true,
    }
}

/// Whether `expr`'s text names `name` as a whole identifier.
fn mentions_name(source: &str, expr: &Expr, name: &str) -> bool {
    super::mentions_python_name(&text_for_range(source, expr.range()), name)
}

fn expr_root_name(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Name(name) => Some(name.id.as_str()),
        Expr::Attribute(attribute) => expr_root_name(attribute.value.as_ref()),
        Expr::Subscript(subscript) => expr_root_name(subscript.value.as_ref()),
        _ => None,
    }
}

fn collect_except_handler_assertions(
    handlers: &[ast::ExceptHandler],
    source: &SourceText<'_>,
    loops: &[String],
    almost_receiver: Option<&str>,
    out: &mut Vec<PythonAssertion>,
) {
    for handler in handlers {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        collect_assertions(&handler.body, source, loops, almost_receiver, out);
    }
}

fn assertion_from_assert(
    assert_stmt: &ast::StmtAssert,
    source: &SourceText<'_>,
    loops: &[String],
) -> PythonAssertion {
    let (mut oracle_kind, mut oracle_strength, oracle_shape) =
        if direct_none_call(&assert_stmt.test).is_some() {
            (
                OracleKind::ExactValue,
                OracleStrength::Strong,
                PythonOracleShape::ExactAssertion,
            )
        } else {
            oracle_for_assert_expr(assert_stmt.test.as_ref(), source)
        };
    // RIPR-SPEC-0238 rule 25: a property check relates the owner to itself
    // or to the value it was given, so it pins no value (#9594).
    let mut owner_exact_callee = None;
    if oracle_strength == OracleStrength::Strong
        && let Expr::Compare(compare) = assert_stmt.test.as_ref()
        && is_property_compare(compare, loops, source)
    {
        oracle_kind = OracleKind::RelationalCheck;
        oracle_strength = OracleStrength::Weak;
        owner_exact_callee = independent_outer_callee(compare, source);
    }
    PythonAssertion {
        text: text_for_range(source, assert_stmt.range).trim().to_string(),
        callable_call: None,
        helper_origin: super::PythonHelperOrigin::Inline,
        // The failure message observes nothing (RIPR-SPEC-0238 rule 4).
        gate_text: format!(
            "assert {}",
            assert_gate_expr(assert_stmt.test.as_ref(), source)
        ),
        exception_body_end: None,
        exception_message_membership: None,
        exception_with_items: None,
        source_range: Some(assert_stmt.range),
        observed_operands: assert_gate_values(assert_stmt.test.as_ref(), source)
            .into_iter()
            .flat_map(|value| match value {
                Expr::Compare(compare) => std::iter::once(compare.left.as_ref())
                    .chain(compare.comparators.iter())
                    .collect(),
                _ => Vec::new(),
            })
            .map(|value| {
                (
                    text_for_range(source, value.range()).trim().to_string(),
                    value.range(),
                )
            })
            .collect(),
        line: line_for_range_start(source, assert_stmt.range),
        oracle_kind,
        oracle_strength,
        oracle_shape,
        bare_bool_call: bare_bool_call(assert_stmt.test.as_ref(), source),
        known_equality_helper: None,
        owner_exact_callee,
        stock_unittest_receiver: false,
    }
}

/// `assert f(lit, ..)` and `assert not f(lit, ..)` with a bare callee name and
/// only literal or plain-name positional arguments. Whether the call pins a
/// value is decided once the callee is resolved (`bool_oracle.rs`); a name
/// argument counts only once its test settles it as a parametrize argname
/// (`bool_oracle::settle_parametrized_names`, #15310).
fn bare_bool_call(expr: &Expr, source: &SourceText<'_>) -> Option<super::PythonBareBoolCall> {
    match expr {
        Expr::UnaryOp(unary) if unary.op == ast::UnaryOp::Not => {
            literal_bool_call(unary.operand.as_ref(), true, source)
                .or_else(|| method_bool_call(unary.operand.as_ref(), true, source))
        }
        // `assert f(lit) is True` / `is False` (#13620): identity with a bool
        // literal pins the same value `== True` / `== False` does, once the
        // owner provably returns a `bool`. `is not`, `==`-free chains and a
        // non-bool literal are not this form.
        Expr::Compare(compare) => {
            let ([ast::CmpOp::Is], [right]) =
                (compare.ops.as_slice(), compare.comparators.as_slice())
            else {
                return None;
            };
            let (call, expected) = match (compare.left.as_ref(), right) {
                (
                    call,
                    Expr::Constant(ast::ExprConstant {
                        value: ast::Constant::Bool(value),
                        ..
                    }),
                )
                | (
                    Expr::Constant(ast::ExprConstant {
                        value: ast::Constant::Bool(value),
                        ..
                    }),
                    call,
                ) => (call, *value),
                _ => return None,
            };
            literal_bool_call(call, !expected, source)
        }
        Expr::Call(call) => unittest_bool_call(call, source)
            .or_else(|| literal_bool_call(expr, false, source))
            .or_else(|| method_bool_call(expr, false, source)),
        other => literal_bool_call(other, false, source),
    }
}

/// `self.assertTrue(f(lit))` / `assertFalse` / `assertIs(f(lit), True)`
/// (#13620). Only the standard unittest receivers count; another receiver may
/// be a project helper. `assertIsNot`, `assertIsNone` and a non-bool literal
/// are not this form.
fn unittest_bool_call(
    call: &ast::ExprCall,
    source: &SourceText<'_>,
) -> Option<super::PythonBareBoolCall> {
    let name = expr_full_name(call.func.as_ref())?;
    let (inner, expected) = if is_unittest_receiver(&name, "assertTrue") {
        (call.args.first()?, true)
    } else if is_unittest_receiver(&name, "assertFalse") {
        (call.args.first()?, false)
    } else if is_unittest_receiver(&name, "assertIs") {
        let [first, second, ..] = call.args.as_slice() else {
            return None;
        };
        match (first, second) {
            (
                inner,
                Expr::Constant(ast::ExprConstant {
                    value: ast::Constant::Bool(value),
                    ..
                }),
            )
            | (
                Expr::Constant(ast::ExprConstant {
                    value: ast::Constant::Bool(value),
                    ..
                }),
                inner,
            ) => (inner, *value),
            _ => return None,
        }
    } else {
        return None;
    };
    let bool_call = literal_bool_call(inner, !expected, source)?;
    // The receiver spelling alone proves nothing: a class in the call's MRO
    // may define its own `assertTrue`, so the call's own class must visibly
    // use stock ones (#17331: judged per class, not file-wide). Asked last:
    // the first ask parses the file.
    source
        .standard_unittest_receivers(stock_receivers::stock_unittest_receivers)
        .at(usize::from(call.range.start()))
        .then_some(bool_call)
}

/// `self.assertTrue/assertFalse/assertIs/assertIn/assertNotIn(..)` whose own
/// class visibly keeps unittest's methods. Asked only for those names: the
/// first ask parses the file.
fn stock_unittest_truthiness_receiver(call: &ast::ExprCall, source: &SourceText<'_>) -> bool {
    let Some(name) = expr_full_name(call.func.as_ref()) else {
        return false;
    };
    [
        "assertTrue",
        "assertFalse",
        "assertIs",
        "assertIn",
        "assertNotIn",
    ]
    .into_iter()
    .any(|method| is_unittest_receiver(&name, method))
        && source
            .standard_unittest_receivers(stock_receivers::stock_unittest_receivers)
            .at(usize::from(call.range.start()))
}

fn literal_bool_call(
    inner: &Expr,
    negated: bool,
    source: &SourceText<'_>,
) -> Option<super::PythonBareBoolCall> {
    let Expr::Call(call) = inner else {
        return None;
    };
    let Expr::Name(callee) = call.func.as_ref() else {
        return None;
    };
    literal_bool_call_args(call, callee.id.as_str(), negated, source)
}

fn literal_bool_call_args(
    call: &ast::ExprCall,
    callee: &str,
    negated: bool,
    source: &SourceText<'_>,
) -> Option<super::PythonBareBoolCall> {
    if !call.keywords.is_empty()
        || !call
            .args
            .iter()
            .all(|argument| is_literal_argument(argument) || matches!(argument, Expr::Name(_)))
    {
        return None;
    }
    Some(super::PythonBareBoolCall {
        callee: callee.to_string(),
        call_text: text_for_range(source, call.range).trim().to_string(),
        bool_arguments: call
            .args
            .iter()
            .map(|argument| match argument {
                Expr::Constant(ast::ExprConstant {
                    value: ast::Constant::Bool(value),
                    ..
                }) => Some(*value),
                _ => None,
            })
            .collect(),
        negated,
        name_arguments: call
            .args
            .iter()
            .filter_map(|argument| match argument {
                Expr::Name(name) => Some(name.id.to_string()),
                _ => None,
            })
            .collect(),
        names_settled: false,
        receiver: None,
    })
}

/// `assert recv.m(lit, ..)` where `recv` is an inline `Cls(..)` or a plain
/// local name (#18687). Whether the receiver provably is a `Cls` and the method
/// returns `bool` is decided later (`bool_oracle/method.rs`).
fn method_bool_call(
    inner: &Expr,
    negated: bool,
    source: &SourceText<'_>,
) -> Option<super::PythonBareBoolCall> {
    let Expr::Call(call) = inner else {
        return None;
    };
    let Expr::Attribute(method) = call.func.as_ref() else {
        return None;
    };
    let receiver = match method.value.as_ref() {
        Expr::Call(constructor) => match constructor.func.as_ref() {
            Expr::Name(class) if is_literal_constructor_call(constructor) => {
                super::PythonBoolReceiver {
                    class: class.id.to_string(),
                    local: None,
                    settled: true,
                }
            }
            _ => return None,
        },
        Expr::Name(local) => super::PythonBoolReceiver {
            class: String::new(),
            local: Some(local.id.to_string()),
            settled: false,
        },
        _ => return None,
    };
    let mut bool_call = literal_bool_call_args(call, method.attr.as_str(), negated, source)?;
    bool_call.receiver = Some(receiver);
    Some(bool_call)
}

/// Whether every constructor argument is a literal (`is_literal_argument`), with
/// no `*args` or `**kwargs`: a fake or fixture argument may change what the
/// receiver's attributes hold (#18687).
pub(super) fn is_literal_constructor_call(call: &ast::ExprCall) -> bool {
    call.args.iter().all(is_literal_argument)
        && call
            .keywords
            .iter()
            .all(|keyword| keyword.arg.is_some() && is_literal_argument(&keyword.value))
}

/// A number, string, bool or `None` literal, with an optional sign on a number.
fn is_literal_argument(expr: &Expr) -> bool {
    match expr {
        Expr::Constant(constant) => matches!(
            constant.value,
            ast::Constant::None
                | ast::Constant::Bool(_)
                | ast::Constant::Str(_)
                | ast::Constant::Int(_)
                | ast::Constant::Float(_)
        ),
        Expr::UnaryOp(unary) => {
            matches!(unary.op, ast::UnaryOp::USub | ast::UnaryOp::UAdd)
                && matches!(
                    unary.operand.as_ref(),
                    Expr::Constant(ast::ExprConstant {
                        value: ast::Constant::Int(_) | ast::Constant::Float(_),
                        ..
                    })
                )
        }
        _ => false,
    }
}

/// The text of an `assert` expression the gates read. An `and` chain is
/// credited by its strongest conjunct (rule 15), so only the conjuncts of that
/// strength are kept: an owner named only in a weaker conjunct
/// (`fee(10) > 0 and other == 5`) is not observed by the strong one.
fn assert_gate_expr(expr: &Expr, source: &SourceText<'_>) -> String {
    assert_gate_values(expr, source)
        .into_iter()
        .map(|value| text_for_range(source, value.range()).trim().to_string())
        .collect::<Vec<_>>()
        .join(" and ")
}

fn assert_gate_values<'a>(expr: &'a Expr, source: &SourceText<'_>) -> Vec<&'a Expr> {
    let Expr::BoolOp(bool_op) = expr else {
        return vec![expr];
    };
    if bool_op.op != ast::BoolOp::And {
        return vec![expr];
    }
    let strength = |value: &Expr| oracle_for_assert_expr(value, source).1.rank();
    let strongest = bool_op
        .values
        .iter()
        .map(strength)
        .max()
        .unwrap_or_default();
    bool_op
        .values
        .iter()
        .filter(|value| strength(value) == strongest)
        .flat_map(|value| assert_gate_values(value, source))
        .collect()
}

fn assertion_from_expr(
    expr: &Expr,
    source: &SourceText<'_>,
    almost_receiver: Option<&str>,
) -> Option<PythonAssertion> {
    let Expr::Call(call) = expr else {
        return None;
    };
    let (oracle_kind, oracle_strength, oracle_shape) =
        oracle_for_call(call, source, almost_receiver)?;
    let text = text_for_range(source, call.range).trim().to_string();
    // Rule 13: the callable form calls its callable, so the gates read that
    // call as they read the body of the `with` form.
    if let Some((callable, arguments)) = exception_assertion_callable(call) {
        // Both unittest and pytest pass keyword arguments on to the callable
        // (`match=` included in pytest's callable form).
        let arguments = arguments
            .iter()
            .map(|argument| text_for_range(source, argument.range()).trim().to_string())
            .chain(
                call.keywords
                    .iter()
                    .map(|keyword| text_for_range(source, keyword.range()).trim().to_string()),
            )
            .collect::<Vec<_>>()
            .join(", ");
        let callable_call = format!(
            "{}({arguments})",
            text_for_range(source, callable.range()).trim()
        );
        return Some(PythonAssertion {
            gate_text: format!("{text}\n{callable_call}"),
            exception_body_end: None,
            exception_message_membership: None,
            exception_with_items: None,
            callable_call: Some(callable_call),
            helper_origin: super::PythonHelperOrigin::Inline,
            text,
            source_range: Some(call.range),
            observed_operands: Vec::new(),
            line: line_for_range_start(source, call.range),
            oracle_kind,
            oracle_strength,
            oracle_shape,
            bare_bool_call: None,
            known_equality_helper: None,
            owner_exact_callee: None,
            stock_unittest_receiver: false,
        });
    }
    let gate_text = compared_operands(call)
        .map(|(first, second)| {
            format!(
                "{}({}, {})",
                text_for_range(source, call.func.range()).trim(),
                text_for_range(source, first.range()).trim(),
                text_for_range(source, second.range()).trim()
            )
        })
        .unwrap_or_else(|| text.clone());
    Some(PythonAssertion {
        text,
        gate_text,
        exception_body_end: None,
        exception_message_membership: None,
        exception_with_items: None,
        callable_call: None,
        helper_origin: super::PythonHelperOrigin::Inline,
        source_range: Some(call.range),
        observed_operands: compared_operands(call)
            .map(|(left, right)| {
                [left, right]
                    .into_iter()
                    .map(|value| {
                        (
                            text_for_range(source, value.range()).trim().to_string(),
                            value.range(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default(),
        line: line_for_range_start(source, call.range),
        oracle_kind,
        oracle_strength,
        oracle_shape,
        bare_bool_call: unittest_bool_call(call, source),
        known_equality_helper: (oracle_shape == PythonOracleShape::UnknownCustomHelper)
            .then(|| known_equality_candidate(call, source))
            .flatten(),
        owner_exact_callee: None,
        stock_unittest_receiver: stock_unittest_truthiness_receiver(call, source),
    })
}

/// `any(<test> for record in caplog.records)`: a membership check over the
/// captured log records, the same output observation as `in caplog.text`.
fn any_over_captured_records(call: &ast::ExprCall) -> bool {
    expr_full_name(call.func.as_ref()).is_some_and(|name| name == "any")
        && matches!(
            call.args.as_slice(),
            [Expr::GeneratorExp(generator)] if iterates_captured_records(&generator.generators)
        )
}

/// Whether a comprehension loops over `caplog.records` itself. Looping over
/// any other output (`result.stdout.splitlines()`) keeps its prior shape.
fn iterates_captured_records(generators: &[ast::Comprehension]) -> bool {
    generators.iter().any(|comprehension| {
        expr_full_name(&comprehension.iter).as_deref() == Some("caplog.records")
    })
}

fn oracle_for_assert_expr(
    expr: &Expr,
    source: &SourceText<'_>,
) -> (OracleKind, OracleStrength, PythonOracleShape) {
    match expr {
        Expr::Compare(compare) => oracle_for_compare(compare, source),
        // `assert a and b` fails when any conjunct is false, so it asserts each
        // conjunct; the strongest one is the assertion's oracle. `or` and
        // other boolean shapes stay smoke.
        Expr::BoolOp(bool_op) if bool_op.op == ast::BoolOp::And => bool_op
            .values
            .iter()
            .map(|value| oracle_for_assert_expr(value, source))
            .max_by_key(|(_, strength, _)| strength.rank())
            .unwrap_or((
                OracleKind::SmokeOnly,
                OracleStrength::Smoke,
                PythonOracleShape::BroadSmokeAssertion,
            )),
        // `assert not any(... for record in caplog.records)` reads the same
        // captured records as the positive form, asserted absent.
        Expr::UnaryOp(unary)
            if unary.op == ast::UnaryOp::Not
                && matches!(
                    unary.operand.as_ref(),
                    Expr::Call(call) if any_over_captured_records(call)
                ) =>
        {
            (
                OracleKind::RelationalCheck,
                OracleStrength::Weak,
                PythonOracleShape::OutputAssertion,
            )
        }
        Expr::Call(call) if any_over_captured_records(call) => (
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
            PythonOracleShape::OutputAssertion,
        ),
        Expr::Call(call) => {
            if expr_full_name(call.func.as_ref()).is_some_and(|name| name == "isinstance") {
                (
                    OracleKind::RelationalCheck,
                    OracleStrength::Weak,
                    PythonOracleShape::BoundaryAssertion,
                )
            } else {
                oracle_for_call(call, source, None).unwrap_or((
                    OracleKind::SmokeOnly,
                    OracleStrength::Smoke,
                    PythonOracleShape::BroadSmokeAssertion,
                ))
            }
        }
        _ => (
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
            PythonOracleShape::BroadSmokeAssertion,
        ),
    }
}

/// The loop variables in scope inside a `for` body: the enclosing ones plus
/// every name its target binds.
fn loop_names(outer: &[String], target: &Expr) -> Vec<String> {
    fn bound(target: &Expr, out: &mut Vec<String>) {
        match target {
            Expr::Name(name) => out.push(name.id.to_string()),
            Expr::Tuple(tuple) => tuple.elts.iter().for_each(|elt| bound(elt, out)),
            Expr::List(list) => list.elts.iter().for_each(|elt| bound(elt, out)),
            Expr::Starred(starred) => bound(starred.value.as_ref(), out),
            _ => {}
        }
    }
    let mut names = outer.to_vec();
    bound(target, &mut names);
    names
}

/// RIPR-SPEC-0238 rule 25: `f(f(x)) == f(x)` compares a call with itself, and
/// `f(1, n) == n` over a loop variable `n` compares a call with a value it
/// was handed. Either holds for many wrong implementations (any constant is
/// idempotent; `n / 1` equals `n`), so neither pins a value. The shared
/// operand may sit anywhere in the call's arguments, keywords included.
fn is_property_compare(compare: &ast::ExprCompare, loops: &[String], source: &str) -> bool {
    let ([ast::CmpOp::Eq], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
    else {
        return false;
    };
    let left = compare.left.as_ref();
    [(left, right), (right, left)]
        .into_iter()
        .any(|(call, other)| {
            let Expr::Call(call) = call else {
                return false;
            };
            let arguments = text_for_range(
                source,
                TextRange::new(call.func.range().end(), call.range.end()),
            );
            match other {
                Expr::Name(name) => {
                    loops.iter().any(|loop_name| loop_name == name.id.as_str())
                        && super::mentions_python_name(&arguments, name.id.as_str())
                }
                Expr::Call(_) => {
                    let inner = code_without_spacing(&text_for_range(source, other.range()));
                    let arguments = code_without_spacing(&arguments);
                    // The shared call must start at an identifier boundary,
                    // so `f(1)` is not found inside `xf(1)`.
                    arguments.match_indices(&inner).any(|(start, _)| {
                        !arguments[..start]
                            .chars()
                            .next_back()
                            .is_some_and(|ch| ch.is_alphanumeric() || ch == '_' || ch == '.')
                    })
                }
                _ => false,
            }
        })
}

/// `f(g(x)) == g(x)`: the bare callee `f` whose result an independent `g(x)`
/// pins (#9814). `g(x)` runs on both sides, so a changed `g` passes through an
/// identity-like `f`; only a changed `f` is discriminated. The outer call takes
/// the shared call as its sole argument and `f` appears nowhere inside it.
/// Whether the finding's owner is `f` is decided per finding in
/// `owner_exact.rs`.
fn independent_outer_callee(compare: &ast::ExprCompare, source: &str) -> Option<String> {
    let ([ast::CmpOp::Eq], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
    else {
        return None;
    };
    [
        (compare.left.as_ref(), right),
        (right, compare.left.as_ref()),
    ]
    .into_iter()
    .find_map(|(outer, shared)| {
        let (Expr::Call(outer), Expr::Call(_)) = (outer, shared) else {
            return None;
        };
        let Expr::Name(callee) = outer.func.as_ref() else {
            return None;
        };
        let [argument] = outer.args.as_slice() else {
            return None;
        };
        if !outer.keywords.is_empty() {
            return None;
        }
        let shared_text = text_for_range(source, shared.range());
        let same = code_without_spacing(&text_for_range(source, argument.range()))
            == code_without_spacing(&shared_text);
        (same && !super::mentions_python_name(&shared_text, callee.id.as_str()))
            .then(|| callee.id.to_string())
    })
}

fn oracle_for_compare(
    compare: &ast::ExprCompare,
    source: &SourceText<'_>,
) -> (OracleKind, OracleStrength, PythonOracleShape) {
    // RIPR-SPEC-0238 rule 2: a single `is` against the `True`/`False` singleton
    // pins the value exactly like `== True|False`, whatever the owner returns.
    let is_bool_identity = matches!(compare.ops.as_slice(), [ast::CmpOp::Is])
        && [compare.left.as_ref(), &compare.comparators[0]]
            .into_iter()
            .any(is_bool_literal);
    let has_exact = is_bool_identity || compare.ops.iter().any(|op| matches!(op, ast::CmpOp::Eq));
    // RIPR-SPEC-0238 rule 1: `==` pins a value only when every operator in the
    // chain is `==` and some link compares two different token sequences
    // (`owner(1) == owner(1)` runs the changed code on both sides, while
    // `owner(1) == owner(1) == 30` still pins the result through its last link).
    let all_exact = is_bool_identity || compare.ops.iter().all(|op| matches!(op, ast::CmpOp::Eq));
    let tautology = std::iter::once(compare.left.as_ref())
        .chain(compare.comparators.iter())
        .collect::<Vec<_>>()
        .windows(2)
        .all(|pair| pins_no_value(source, pair[0], pair[1]));
    let (kind, strength) = if has_exact && all_exact && !tautology {
        (OracleKind::ExactValue, OracleStrength::Strong)
    } else {
        (OracleKind::RelationalCheck, OracleStrength::Weak)
    };
    let shape = if compare_observes_output(compare) {
        PythonOracleShape::OutputAssertion
    } else if compare_observes_status_code(compare) {
        PythonOracleShape::StatusCodeAssertion
    } else if compare_observes_exception_value(compare) {
        PythonOracleShape::ExceptionAssertion
    } else if compare_observes_field(compare) {
        PythonOracleShape::FieldAssertion
    } else if compare.ops.iter().any(|op| {
        matches!(
            op,
            ast::CmpOp::Lt | ast::CmpOp::LtE | ast::CmpOp::Gt | ast::CmpOp::GtE
        )
    }) {
        PythonOracleShape::BoundaryAssertion
    } else if has_exact {
        PythonOracleShape::ExactAssertion
    } else {
        PythonOracleShape::BoundaryAssertion
    };
    (kind, strength, shape)
}

/// An explicit identity check on a whole call result pins the singleton.
pub(super) fn direct_none_call(expr: &Expr) -> Option<(String, &ast::ExprCall)> {
    let Expr::Compare(compare) = expr else {
        return None;
    };
    let ([ast::CmpOp::Is], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
    else {
        return None;
    };
    let call = match (compare.left.as_ref(), right) {
        (Expr::Call(call), none) | (none, Expr::Call(call)) if is_none_literal(none) => call,
        _ => return None,
    };
    Some((plain_dotted_name(&call.func)?, call))
}

fn is_bool_literal(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::Bool(_),
            ..
        })
    )
}

fn compare_observes_output(compare: &ast::ExprCompare) -> bool {
    expr_observes_output(compare.left.as_ref())
        || compare.comparators.iter().any(expr_observes_output)
}

fn compare_observes_status_code(compare: &ast::ExprCompare) -> bool {
    expr_observes_status_code(compare.left.as_ref())
        || compare.comparators.iter().any(expr_observes_status_code)
}

fn compare_observes_field(compare: &ast::ExprCompare) -> bool {
    expr_observes_field(compare.left.as_ref())
        || compare.comparators.iter().any(expr_observes_field)
}

fn compare_observes_exception_value(compare: &ast::ExprCompare) -> bool {
    let operands = std::iter::once(compare.left.as_ref()).chain(compare.comparators.iter());
    let mut saw_exception = false;
    for operand in operands {
        if expr_observes_exception_value(operand) {
            saw_exception = true;
        } else if compare_operand_breaks_exception_exclusivity(operand) {
            return false;
        }
    }
    saw_exception
}

/// A compare operand that reads production behavior rather than only the
/// captured exception (#6910 item 4; mixed `scale(2) == excinfo.value` stays
/// eligible for return-family selection).
fn compare_operand_breaks_exception_exclusivity(expr: &Expr) -> bool {
    match expr {
        Expr::Call(_) => true,
        Expr::Attribute(attribute) => {
            compare_operand_breaks_exception_exclusivity(attribute.value.as_ref())
        }
        Expr::Subscript(subscript) => {
            if expr_observes_exception_value(expr) {
                false
            } else {
                compare_operand_breaks_exception_exclusivity(subscript.value.as_ref())
                    || compare_operand_breaks_exception_exclusivity(subscript.slice.as_ref())
            }
        }
        Expr::BoolOp(bool_op) => bool_op
            .values
            .iter()
            .any(compare_operand_breaks_exception_exclusivity),
        _ => false,
    }
}

fn expr_observes_exception_value(expr: &Expr) -> bool {
    expr_full_name(expr)
        .is_some_and(|name| name == "excinfo.value" || name.starts_with("excinfo.value."))
        || match expr {
            Expr::Attribute(attribute) => {
                expr_full_name(attribute.value.as_ref()).is_some_and(|base| base == "excinfo")
                    && attribute.attr.as_str() == "value"
            }
            Expr::Subscript(subscript) => {
                expr_observes_exception_value(subscript.value.as_ref())
                    || expr_observes_exception_value(subscript.slice.as_ref())
            }
            _ => false,
        }
}

fn expr_observes_output(expr: &Expr) -> bool {
    expr_full_name(expr).is_some_and(|name| {
        name == "caplog.text"
            || name == "caplog.messages"
            || name == "caplog.records"
            || name == "capsys.readouterr.out"
            || name.ends_with(".output")
            || name.ends_with(".stdout")
            || name.ends_with(".stderr")
            || name.ends_with(".text")
    }) || match expr {
        Expr::Call(call) => {
            expr_full_name(call.func.as_ref()).is_some_and(|name| name == "capsys.readouterr")
                || call.args.iter().any(expr_observes_output)
                || call
                    .keywords
                    .iter()
                    .any(|keyword| expr_observes_output(&keyword.value))
        }
        Expr::Attribute(attribute) => expr_observes_output(attribute.value.as_ref()),
        Expr::Subscript(subscript) => {
            expr_observes_output(subscript.value.as_ref())
                || expr_observes_output(subscript.slice.as_ref())
        }
        Expr::BoolOp(bool_op) => bool_op.values.iter().any(expr_observes_output),
        // `any(... for record in caplog.records)` and `[... for record in
        // caplog.records]` read the captured records.
        Expr::GeneratorExp(generator) => iterates_captured_records(&generator.generators),
        Expr::ListComp(list) => iterates_captured_records(&list.generators),
        _ => false,
    }
}

fn expr_observes_status_code(expr: &Expr) -> bool {
    expr_full_name(expr).is_some_and(|name| {
        name.ends_with(".status_code") || name.ends_with(".status") || name.ends_with(".exit_code")
    })
}

fn expr_observes_field(expr: &Expr) -> bool {
    if expr_observes_exception_value(expr) {
        return false;
    }
    match expr {
        Expr::Attribute(attribute) => {
            !expr_observes_status_code(expr)
                && !expr_observes_output(expr)
                && !expr_observes_output(attribute.value.as_ref())
        }
        Expr::Subscript(_) => true,
        Expr::Call(call) => {
            call.args.iter().any(expr_observes_field)
                || call
                    .keywords
                    .iter()
                    .any(|keyword| expr_observes_field(&keyword.value))
        }
        Expr::BoolOp(bool_op) => bool_op.values.iter().any(expr_observes_field),
        _ => false,
    }
}

fn oracle_for_call(
    call: &ast::ExprCall,
    source: &SourceText<'_>,
    almost_receiver: Option<&str>,
) -> Option<(OracleKind, OracleStrength, PythonOracleShape)> {
    let name = expr_full_name(call.func.as_ref())?;
    let last_segment = name.rsplit('.').next().unwrap_or(name.as_str());
    if matches!(
        last_segment,
        "assertEqual" | "assertDictEqual" | "assertAlmostEqual"
    ) && (last_segment != "assertAlmostEqual" || bound_almost_receiver(call, almost_receiver))
        && compared_operands(call)
            .is_some_and(|(first, second)| pins_no_value(source, first, second))
    {
        // RIPR-SPEC-0238 rule 1: comparing an expression with itself, or with
        // a side made only of `ANY`, pins nothing.
        return Some((
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
            oracle_shape_for_call_arguments(call, PythonOracleShape::BoundaryAssertion),
        ));
    }
    match last_segment {
        // Only the bounded standard unittest context above promotes this call.
        "assertListEqual" => Some((
            OracleKind::Unknown,
            OracleStrength::Unknown,
            PythonOracleShape::UnknownCustomHelper,
        )),
        "assertEqual" => Some((
            OracleKind::ExactValue,
            OracleStrength::Strong,
            oracle_shape_for_call_arguments(call, PythonOracleShape::ExactAssertion),
        )),
        "assertDictEqual" => Some((
            OracleKind::ExactValue,
            OracleStrength::Strong,
            oracle_shape_for_call_arguments(call, PythonOracleShape::FieldAssertion),
        )),
        // #17435: `assertNotIn` is the same weak membership check as a bare
        // `assert x not in y`, which is already graded; leaving it out made
        // its test read as having no assertion at all.
        "assertIn" | "assertNotIn" | "assertRegex" => Some((
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
            oracle_shape_for_call_arguments(call, PythonOracleShape::FieldAssertion),
        )),
        "assertNotEqual" => Some((
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
            oracle_shape_for_call_arguments(call, PythonOracleShape::BoundaryAssertion),
        )),
        // RIPR-SPEC-0238 rule 12: at its default tolerance the call pins the
        // value; an explicit band may admit the old value. Only unittest
        // receivers count; another receiver may be a project helper.
        "assertAlmostEqual" if bound_almost_receiver(call, almost_receiver) => {
            let explicit = |position: usize, keyword: &str| {
                call.args
                    .get(position)
                    .or_else(|| keyword_value(call, keyword))
                    .is_some_and(|value| !is_none_literal(value))
            };
            // A spread (`*rest`, `**tolerance`) may carry `places` or `delta`.
            let spread = call
                .args
                .iter()
                .any(|argument| matches!(argument, Expr::Starred(_)))
                || call.keywords.iter().any(|keyword| keyword.arg.is_none());
            if spread || explicit(2, "places") || explicit(4, "delta") {
                Some((
                    OracleKind::RelationalCheck,
                    OracleStrength::Weak,
                    oracle_shape_for_call_arguments(call, PythonOracleShape::BoundaryAssertion),
                ))
            } else {
                Some((
                    OracleKind::ExactValue,
                    OracleStrength::Strong,
                    oracle_shape_for_call_arguments(call, PythonOracleShape::ExactAssertion),
                ))
            }
        }
        "assertTrue" | "assertFalse" => Some((
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
            PythonOracleShape::BroadSmokeAssertion,
        )),
        // #13620: `assertIs(f(x), True)` is an identity check against a bool
        // literal. It is weak until `bool_oracle.rs` resolves a bool owner;
        // any other `assertIs` stays unrecorded as before.
        "assertIs"
            if is_unittest_receiver(&name, "assertIs")
                && call.args.iter().take(2).any(|argument| {
                    matches!(
                        argument,
                        Expr::Constant(ast::ExprConstant {
                            value: ast::Constant::Bool(_),
                            ..
                        })
                    )
                }) =>
        {
            Some((
                OracleKind::RelationalCheck,
                OracleStrength::Weak,
                PythonOracleShape::BoundaryAssertion,
            ))
        }
        "assertRaisesRegex"
            if call
                .args
                .get(1)
                .or_else(|| keyword_value(call, "expected_regex"))
                .is_some_and(|pattern| {
                    is_trivial_message_pattern(pattern, source, usize::from(call.range.start()))
                }) =>
        {
            Some((
                OracleKind::BroadError,
                OracleStrength::Weak,
                PythonOracleShape::ExceptionAssertion,
            ))
        }
        "assertRaisesRegex" => Some((
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
            PythonOracleShape::ExceptionAssertion,
        )),
        "assertRaises" => Some((
            OracleKind::BroadError,
            OracleStrength::Weak,
            PythonOracleShape::ExceptionAssertion,
        )),
        "raises" if name == "pytest.raises" || name == "raises" => {
            // Rule 13: in the callable form pytest passes `match=` to the
            // callable instead of checking the message.
            let call_start = usize::from(call.range.start());
            let pattern = keyword_value(call, "match").filter(|_| call.args.len() < 2);
            if pattern
                .is_some_and(|pattern| !is_trivial_message_pattern(pattern, source, call_start))
            {
                Some((
                    OracleKind::ExactErrorVariant,
                    OracleStrength::Strong,
                    PythonOracleShape::ExceptionAssertion,
                ))
            } else {
                Some((
                    OracleKind::BroadError,
                    OracleStrength::Weak,
                    PythonOracleShape::ExceptionAssertion,
                ))
            }
        }
        "assert_called"
        | "assert_called_once"
        | "assert_called_with"
        | "assert_called_once_with"
        | "assert_any_call"
        | "assert_has_calls"
        | "assert_not_called"
        | "assert_awaited"
        | "assert_awaited_once"
        | "assert_awaited_with"
        | "assert_awaited_once_with" => Some((
            OracleKind::MockExpectation,
            OracleStrength::Medium,
            PythonOracleShape::MockExpectation,
        )),
        _ if looks_like_custom_assertion_helper(&name)
            || chain_calls_assertion_helper(call.func.as_ref()) =>
        {
            Some((
                OracleKind::Unknown,
                OracleStrength::Unknown,
                PythonOracleShape::UnknownCustomHelper,
            ))
        }
        _ => None,
    }
}

/// RIPR-SPEC-0238 rule 3: a fluent chain whose callee contains an
/// assertion-helper call (`assert_that(x).is_equal_to(y)`).
fn chain_calls_assertion_helper(func: &Expr) -> bool {
    match func {
        Expr::Attribute(attribute) => chain_calls_assertion_helper(attribute.value.as_ref()),
        Expr::Call(call) => {
            expr_full_name(call.func.as_ref())
                .is_some_and(|name| looks_like_custom_assertion_helper(&name))
                || chain_calls_assertion_helper(call.func.as_ref())
        }
        _ => false,
    }
}

fn is_none_literal(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::None,
            ..
        })
    )
}

/// RIPR-SPEC-0238 rule 13: the callable an exception assertion calls, and the
/// positional arguments it passes, when the callable is a bare or dotted name
/// (`assertRaisesRegex(KeyError, 'empty', parse, '')`).
pub(super) fn exception_assertion_callable(call: &ast::ExprCall) -> Option<(&Expr, &[Expr])> {
    let name = expr_full_name(call.func.as_ref())?;
    let last_segment = name.rsplit('.').next().unwrap_or(name.as_str());
    let position = match last_segment {
        "assertRaises" => 1,
        "assertRaisesRegex" => 2,
        "raises" if name == "pytest.raises" || name == "raises" => 1,
        _ => return None,
    };
    let callable = call.args.get(position)?;
    expr_full_name(callable)
        .filter(|_| matches!(callable, Expr::Name(_) | Expr::Attribute(_)))
        .map(|_| (callable, &call.args[position + 1..]))
}

/// The two operands a comparison assertion call compares, positional or named
/// (`first=`, `second=`); never its `msg`.
fn compared_operands(call: &ast::ExprCall) -> Option<(&Expr, &Expr)> {
    let name = expr_full_name(call.func.as_ref())?;
    let last_segment = name.rsplit('.').next().unwrap_or(name.as_str());
    if !matches!(
        last_segment,
        "assertEqual" | "assertDictEqual" | "assertAlmostEqual" | "assertNotEqual" | "assertIn"
    ) {
        return None;
    }
    let keyword = |arg: &str| {
        call.keywords
            .iter()
            .find(|keyword| {
                keyword
                    .arg
                    .as_ref()
                    .is_some_and(|name| name.as_str() == arg)
            })
            .map(|keyword| &keyword.value)
    };
    let mut positional = call.args.iter();
    let first = positional.next().or_else(|| keyword("first"))?;
    let second = positional.next().or_else(|| keyword("second"))?;
    Some((first, second))
}

/// Whether an equality between `left` and `right` pins no value: the two are
/// the same token sequence, or one side is made only of `unittest.mock.ANY`
/// (RIPR-SPEC-0238 rule 1).
fn pins_no_value(source: &SourceText<'_>, left: &Expr, right: &Expr) -> bool {
    same_tokens(source, left, right)
        || [left, right].into_iter().any(|side| {
            // The shape check comes first so a file is scanned for its
            // bindings only when some side could be a wildcard at all.
            wildcard::could_be_wildcard_only(side)
                && wildcard::is_wildcard_only(side, source.wildcard_bindings(wildcard::scan))
        })
}

/// Whether two expressions are the same token sequence, ignoring whitespace
/// outside string literals (RIPR-SPEC-0238 rule 1).
fn same_tokens(source: &str, left: &Expr, right: &Expr) -> bool {
    let left = text_for_range(source, left.range());
    let right = text_for_range(source, right.range());
    !left.is_empty() && code_without_spacing(&left) == code_without_spacing(&right)
}

fn code_without_spacing(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in text.chars() {
        match quote {
            Some(open) => {
                out.push(ch);
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == open {
                    quote = None;
                }
            }
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                out.push(ch);
            }
            None if ch.is_whitespace() => {}
            None => out.push(ch),
        }
    }
    out
}

fn keyword_value<'a>(call: &'a ast::ExprCall, name: &str) -> Option<&'a Expr> {
    call.keywords
        .iter()
        .find(|keyword| keyword.arg.as_ref().is_some_and(|arg| arg.as_str() == name))
        .map(|keyword| &keyword.value)
}

/// RIPR-SPEC-0238 rule 2: a literal message pattern that admits any message
/// (`''`, `.*`, `.+`, `^`, `$`, `^.*$`, `(?s).*`), or an alternation that can
/// admit both the old and the new message (`'empty|blank'`), pins only the
/// exception class, as does a literal `None` (matching disabled). A bare name reads as the string literal it is bound to
/// when the file assigns that name exactly once, to a literal (Decision 5).
fn is_trivial_message_pattern(pattern: &Expr, source: &str, call_start: usize) -> bool {
    let text = match pattern {
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::Str(text),
            ..
        }) => text.as_str(),
        // `match=None` / `assertRaisesRegex(E, None)` disables message
        // matching in pytest and unittest, so it pins only the class.
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::None,
            ..
        }) => return true,
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::Bytes(bytes),
            ..
        }) => return std::str::from_utf8(bytes).is_ok_and(pattern_admits_any_message),
        Expr::Name(name) => {
            return name_bound_once_to_literal(source, name.id.as_str(), call_start)
                .is_some_and(|text| pattern_admits_any_message(&text));
        }
        _ => return false,
    };
    pattern_admits_any_message(text)
}

/// The line holding the `:` that ends a `def` signature starting at
/// `def_line`: the first colon outside strings and brackets. `None` when no
/// such line is found.
fn signature_end(lines: &[&str], def_line: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (index, line) in lines.iter().enumerate().skip(def_line) {
        let mut escaped = false;
        for ch in line.chars() {
            if let Some(open) = quote {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == open {
                    quote = None;
                }
                continue;
            }
            match ch {
                '\'' | '"' => quote = Some(ch),
                '#' => break,
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = depth.saturating_sub(1),
                ':' if depth == 0 => return Some(index),
                _ => {}
            }
        }
        quote = None;
    }
    None
}

/// The source lines a bare `name` at `call_start` can be bound by: the
/// enclosing function's body plus module-level (unindented) lines, so a
/// same-named binding in another function cannot supply the pattern. `None`
/// when the enclosing function takes `name` as a parameter (a fixture,
/// parametrize argument or default), since its value is then not read from
/// an assignment. Without an enclosing function the whole file is visible.
fn visible_scope_text(source: &str, name: &str, call_start: usize) -> Option<String> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let raw: Vec<&str> = source.split_inclusive('\n').collect();
    let lines: Vec<&str> = raw
        .iter()
        .map(|line| line.trim_end_matches(['\r', '\n']))
        .collect();
    let mut offset = 0;
    let mut call_line = lines.len();
    for (index, line) in raw.iter().enumerate() {
        if call_start < offset + line.len() {
            call_line = index;
            break;
        }
        offset += line.len();
    }
    let Some(call_text) = lines.get(call_line) else {
        return Some(source.to_string());
    };
    let mut threshold = indent(call_text);
    let mut def_line = None;
    for index in (0..call_line).rev() {
        let line = lines[index];
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') || indent(line) >= threshold {
            continue;
        }
        if trimmed.starts_with("def ") || trimmed.starts_with("async def ") {
            def_line = Some(index);
            break;
        }
        threshold = indent(line);
        if threshold == 0 {
            break;
        }
    }
    let Some(def_line) = def_line else {
        return Some(source.to_string());
    };
    let def_indent = indent(lines[def_line]);
    // A def nested in another def or in an `if`/`try` block reads names the
    // enclosing scope binds, which this scan does not model: keep the whole
    // file, as before.
    // Only lines that actually enclose the def count; a `class` body does
    // not make a method nested.
    let mut enclosing_indent = def_indent;
    let mut nested = false;
    for index in (0..def_line).rev() {
        let line = lines[index];
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') || indent(line) >= enclosing_indent {
            continue;
        }
        if !trimmed.starts_with("class ") {
            nested = true;
            break;
        }
        enclosing_indent = indent(line);
        if enclosing_indent == 0 {
            break;
        }
    }
    let Some(body_start) = signature_end(&lines, def_line).filter(|_| !nested) else {
        return Some(source.to_string());
    };
    let signature = lines[def_line..=body_start].join("\n");
    if super::mentions_python_name(&signature, name) {
        return None;
    }
    let body_end = (body_start + 1..lines.len())
        .find(|&index| !lines[index].trim().is_empty() && indent(lines[index]) <= def_indent)
        .unwrap_or(lines.len());
    let visible = lines.iter().enumerate().filter(|(index, line)| {
        (*index > body_start && *index < body_end) || (indent(line) == 0 && !line.trim().is_empty())
    });
    Some(
        visible
            .map(|(_, line)| *line)
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// The string literal `name` is bound to when the file has exactly one
/// assignment to it (`name = '.*'`) and that assignment is a plain literal
/// (`name = None` reads as the empty pattern).
fn name_bound_once_to_literal(source: &str, name: &str, call_start: usize) -> Option<String> {
    let scope = visible_scope_text(source, name, call_start)?;
    let mut assignments = scope.lines().filter_map(|line| {
        let (target, value) = line.split_once('=')?;
        let value = value.strip_prefix('=').map_or(Some(value), |_| None)?;
        (target.trim() == name).then(|| {
            // An unspaced `name=None` is a default argument (a wrapped
            // signature or call), not an assignment.
            if value.trim() == "None" && !(target.ends_with(' ') && value.starts_with(' ')) {
                "<default-argument>"
            } else {
                value.trim()
            }
        })
    });
    let value = assignments.next()?;
    if assignments.next().is_some() {
        return None;
    }
    // `name = None` disables matching like `''` does: it admits any message.
    if value == "None" {
        return Some(String::new());
    }
    let value = value.strip_prefix('r').unwrap_or(value);
    let quote = value.chars().next().filter(|ch| matches!(ch, '\'' | '"'))?;
    let inner = value.strip_prefix(quote)?.strip_suffix(quote)?;
    (!inner.contains(quote)).then(|| inner.to_string())
}

fn pattern_admits_any_message(text: &str) -> bool {
    if matches!(text, "" | ".*" | ".+" | "^" | "$" | "^.*$" | "(?s).*") {
        return true;
    }
    let mut escaped = false;
    let mut in_class = false;
    for ch in text.chars() {
        match ch {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' => in_class = true,
            ']' => in_class = false,
            '|' if !in_class => return true,
            _ => {}
        }
    }
    false
}

fn oracle_shape_for_call_arguments(
    call: &ast::ExprCall,
    fallback: PythonOracleShape,
) -> PythonOracleShape {
    if call.args.iter().any(expr_observes_output)
        || call
            .keywords
            .iter()
            .any(|keyword| expr_observes_output(&keyword.value))
    {
        PythonOracleShape::OutputAssertion
    } else if call.args.iter().any(expr_observes_status_code)
        || call
            .keywords
            .iter()
            .any(|keyword| expr_observes_status_code(&keyword.value))
    {
        PythonOracleShape::StatusCodeAssertion
    } else if call.args.iter().any(expr_observes_field)
        || call
            .keywords
            .iter()
            .any(|keyword| expr_observes_field(&keyword.value))
    {
        PythonOracleShape::FieldAssertion
    } else {
        fallback
    }
}

fn looks_like_custom_assertion_helper(name: &str) -> bool {
    name.rsplit('.')
        .next()
        .is_some_and(|segment| segment.starts_with("assert_") || segment == "assert_that")
}

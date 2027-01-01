//! #23280: a call that hands back the value from before it.
//!
//! `self.next.fetch_add(1, Relaxed)` returns the old counter whatever is
//! added, and `mem::replace(&mut self.a, n * 2)` the old field whatever is put
//! in. When the change sits in what is added or put in, the value of the first
//! call of the owner is the same on both versions. A test sees the change only
//! when it calls the owner again or reads the place afterwards.
//!
//! [`OldValueReturned::of`] reads the changed line: the owner's returned
//! expression, equal on both versions but for the argument (or the
//! `fetch_*` method) of one such call. The new argument must not panic where
//! the old one does not, so arithmetic is read only over small literals.
//!
//! [`OldValueReturned::is_all_that`] reads the test: one call of the owner, and
//! after it nothing but the result of that call, literals and types. Anything
//! else, a loop, a closure, a second call or an earlier local named again,
//! leaves the credit as it was.

use super::builder_override::cached_test_body_syntax;
use super::reach::invokes_opaque_macro;
use super::transitive_reach::indexed_declaration;
use crate::analysis::facts::FunctionSummary;
use crate::analysis::rust_index::{RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_expression;
use crate::domain::{Probe, ProbeFamily};
use ra_ap_syntax::ast::{HasArgList, HasName};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, ast};
use std::collections::BTreeSet;

/// Atomic methods that return the value before the write.
const FETCHES: [&str; 8] = [
    "fetch_add",
    "fetch_and",
    "fetch_max",
    "fetch_min",
    "fetch_nand",
    "fetch_or",
    "fetch_sub",
    "fetch_xor",
];

const ORDERINGS: [&str; 5] = ["AcqRel", "Acquire", "Relaxed", "Release", "SeqCst"];

const STANDARD_ASSERTIONS: [&str; 6] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
];

/// The most a changed sum or product may come to: it then fits every number
/// type, so neither version overflows.
const SMALLEST_MAX: u128 = 127;

pub(in crate::analysis) struct OldValueReturned {
    /// How many `+` and `*` the longer of the two arguments holds; the largest
    /// literal in them.
    operators: u32,
    largest: u128,
    owner_name: String,
}

/// One call that hands back the old value.
struct HandingBack {
    call: SyntaxNode,
    place: String,
    argument: ast::Expr,
}

impl OldValueReturned {
    pub(in crate::analysis) fn of(
        probe: &Probe,
        owner: &FunctionSummary,
        index: &RustIndex,
    ) -> Option<Self> {
        if probe.family != ProbeFamily::ReturnValue
            || super::element_field_pin::workspace_has_visible_non_plain_drop(index)
        {
            return None;
        }
        let names = FETCHES.iter().chain(&["swap", "replace"]);
        let after = probe.after.as_deref()?;
        if !names.clone().any(|name| after.contains(name)) {
            return None;
        }
        let old = parse_clean_expression(probe.before.as_deref()?.trim())?;
        let new = parse_clean_expression(after.trim())?;
        // A workspace function of the name may return anything.
        let functions = index.functions();
        if names.clone().any(|name| {
            after.contains(name) && functions.iter().any(|function| function.name == *name)
        }) {
            return None;
        }
        let declaration = indexed_declaration(index, owner)?;
        let tail = declaration.body()?.tail_expr()?;
        if compact(tail.syntax()) != compact(new.syntax()) {
            return None;
        }
        let source = &index.files().get(&owner.file)?.source;
        let old_call = handing_back(&old, source)?;
        let new_call = handing_back(&new, source)?;
        if old_call.place != new_call.place
            || around(&old, &old_call.call)? != around(&new, &new_call.call)?
        {
            return None;
        }
        // The argument reads parameters, not what the owner made of them.
        let parameters: BTreeSet<String> = declaration
            .param_list()?
            .params()
            .filter_map(|parameter| match parameter.pat()? {
                ast::Pat::IdentPat(pattern) => Some(pattern.name()?.text().to_string()),
                _ => None,
            })
            .collect();
        let rebinds = declaration
            .body()?
            .syntax()
            .descendants()
            .any(|node| ast::LetStmt::can_cast(node.kind()));
        let mut read = Self {
            operators: 0,
            largest: 0,
            owner_name: owner.name.clone(),
        };
        for argument in [&old_call.argument, &new_call.argument] {
            let mut operators = 0;
            read.read_argument(argument, &mut operators)?;
            let plain = argument
                .syntax()
                .descendants()
                .filter_map(ast::PathExpr::cast)
                .all(|path| parameters.contains(&path.syntax().text().to_string()));
            if operators > 0 && (rebinds || !plain) {
                return None;
            }
            read.operators = read.operators.max(operators);
        }
        Some(read)
    }

    /// Only what cannot panic or run other code: names, fields, literals,
    /// `Some(..)`, and sums and products.
    fn read_argument(&mut self, argument: &ast::Expr, operators: &mut u32) -> Option<()> {
        match argument {
            ast::Expr::Literal(literal) => {
                if let Some(value) = number(literal) {
                    self.largest = self.largest.max(value?);
                }
                Some(())
            }
            ast::Expr::PathExpr(_) => Some(()),
            ast::Expr::FieldExpr(field) => {
                matches!(field.expr()?, ast::Expr::PathExpr(_)).then_some(())
            }
            ast::Expr::ParenExpr(inner) => self.read_argument(&inner.expr()?, operators),
            ast::Expr::BinExpr(binary) => {
                matches!(
                    binary.op_kind()?,
                    ast::BinaryOp::ArithOp(ast::ArithOp::Add | ast::ArithOp::Mul)
                )
                .then_some(())?;
                *operators += 1;
                self.read_argument(&binary.lhs()?, operators)?;
                self.read_argument(&binary.rhs()?, operators)
            }
            ast::Expr::CallExpr(call) => {
                if call.expr()?.syntax().text() != "Some" {
                    return None;
                }
                let mut arguments = call.arg_list()?.args();
                let (Some(only), None) = (arguments.next(), arguments.next()) else {
                    return None;
                };
                self.read_argument(&only, operators)
            }
            _ => None,
        }
    }

    /// Whether the value one call of the owner hands back is all that `test`
    /// can see of it.
    pub(in crate::analysis) fn is_all_that(
        &self,
        test: &TestSummary,
        reaches_owner: &dyn Fn(&str) -> bool,
    ) -> bool {
        test.generated.is_none() && self.reads_only_the_first(test, reaches_owner) == Some(true)
    }

    fn reads_only_the_first(
        &self,
        test: &TestSummary,
        reaches_owner: &dyn Fn(&str) -> bool,
    ) -> Option<bool> {
        if !test.body.contains(self.owner_name.as_str()) || invokes_opaque_macro(&test.body) {
            return None;
        }
        let syntax = cached_test_body_syntax(test)?;
        let function = (syntax.tree.syntax().descendants()).find_map(ast::Fn::cast)?;
        let body = function.body()?;
        let mut called = false;
        // Locals bound before the call may alias the place.
        let mut before = BTreeSet::new();
        let tail = body.tail_expr().map(|tail| (None, tail));
        let statements = body.statements().map(|statement| match statement {
            ast::Stmt::LetStmt(statement) if statement.let_else().is_none() => {
                let ast::Pat::IdentPat(pattern) = statement.pat()? else {
                    return None;
                };
                Some((
                    Some(pattern.name()?.text().to_string()),
                    statement.initializer()?,
                ))
            }
            ast::Stmt::ExprStmt(statement) => Some((None, statement.expr()?)),
            _ => None,
        });
        for step in statements.chain(tail.map(Some)) {
            let (bound, value) = step?;
            for part in operands(&value)? {
                let holds = self.calls_of_the_owner(&part, reaches_owner)?;
                if holds.len() > 1 || (called && !holds.is_empty()) {
                    return None;
                }
                let Some(call) = holds.into_iter().next() else {
                    if called && !reads_no_place(part.syntax(), None, &before)? {
                        return None;
                    }
                    if !called {
                        before.extend(names_in(part.syntax()));
                    }
                    continue;
                };
                called = true;
                before.extend(names_in(&call));
                if !reads_no_place(part.syntax(), Some(&call), &before)? {
                    return None;
                }
            }
            if let Some(bound) = bound {
                // The result's own name, or one that hides an earlier local.
                if called {
                    before.remove(&bound);
                } else {
                    before.insert(bound);
                }
            }
        }
        Some(called)
    }

    /// The calls of the owner in `part`, `None` when something else in it may
    /// run the owner or when a call may run more or less than once.
    fn calls_of_the_owner(
        &self,
        part: &ast::Expr,
        reaches_owner: &dyn Fn(&str) -> bool,
    ) -> Option<Vec<SyntaxNode>> {
        let mut found = Vec::new();
        for node in part.syntax().descendants() {
            if matches!(
                node.kind(),
                SyntaxKind::CLOSURE_EXPR
                    | SyntaxKind::FOR_EXPR
                    | SyntaxKind::WHILE_EXPR
                    | SyntaxKind::LOOP_EXPR
                    | SyntaxKind::IF_EXPR
                    | SyntaxKind::MATCH_EXPR
                    | SyntaxKind::BLOCK_EXPR
                    | SyntaxKind::AWAIT_EXPR
            ) {
                return None;
            }
            let Some(name) = ast::NameRef::cast(node.clone()) else {
                continue;
            };
            let word = name.text().trim_start_matches("r#").to_string();
            if word != self.owner_name {
                if reaches_owner(&word) {
                    return None;
                }
                continue;
            }
            let call = match node.parent().and_then(ast::MethodCallExpr::cast) {
                Some(call) => call.syntax().clone(),
                None => node.ancestors().find_map(|above| {
                    let call = ast::CallExpr::cast(above)?;
                    let callee = call.expr()?;
                    (callee.syntax().text_range().end() == node.text_range().end())
                        .then(|| call.syntax().clone())
                })?,
            };
            if self.operators > 0 && !self.stays_small(&call)? {
                return None;
            }
            found.push(call);
        }
        Some(found)
    }

    /// Whether every argument of `call` is a literal and no result of the
    /// owner's arithmetic on them overflows.
    fn stays_small(&self, call: &SyntaxNode) -> Option<bool> {
        let arguments = call.children().find_map(ast::ArgList::cast)?;
        let mut largest = self.largest.max(2);
        for argument in arguments.args() {
            match argument {
                ast::Expr::Literal(literal) => {
                    if let Some(value) = number(&literal) {
                        largest = largest.max(value?);
                    }
                }
                // The place itself: `bump(&t, 2)`.
                ast::Expr::RefExpr(_) => {}
                _ => return Some(false),
            }
        }
        Some(
            largest
                .checked_pow(self.operators + 1)
                .is_some_and(|most| most <= SMALLEST_MAX),
        )
    }
}

/// The whole number `literal` writes: `None` when it writes no number,
/// `Some(None)` when the number is not read.
fn number(literal: &ast::Literal) -> Option<Option<u128>> {
    match literal.kind() {
        ast::LiteralKind::IntNumber(number) => Some(number.value().ok()),
        ast::LiteralKind::FloatNumber(_) => Some(Some(0)),
        _ => None,
    }
}

fn compact(node: &SyntaxNode) -> String {
    node.text().to_string().split_whitespace().collect()
}

/// The text of `whole` around `call`, when it only wraps the result: literals,
/// operators, a cast, and a type's constructor.
fn around(whole: &ast::Expr, call: &SyntaxNode) -> Option<String> {
    for node in whole.syntax().descendants() {
        if call.text_range().contains_range(node.text_range()) {
            continue;
        }
        let wraps = match ast::Expr::cast(node.clone()) {
            None => !ast::Item::can_cast(node.kind()),
            Some(ast::Expr::PathExpr(path)) => {
                path.syntax()
                    .parent()
                    .is_some_and(|parent| ast::CallExpr::can_cast(parent.kind()))
                    && last_segment(&path).is_some_and(|name| starts_upper(&name))
            }
            Some(
                ast::Expr::Literal(_)
                | ast::Expr::BinExpr(_)
                | ast::Expr::CastExpr(_)
                | ast::Expr::ParenExpr(_)
                | ast::Expr::CallExpr(_),
            ) => true,
            Some(_) => false,
        };
        if !wraps {
            return None;
        }
    }
    let text = whole.syntax().text().to_string();
    let start = usize::from(call.text_range().start() - whole.syntax().text_range().start());
    let end = start + usize::from(call.text_range().len());
    let kept = format!("{}\u{0}{}", text.get(..start)?, text.get(end..)?);
    Some(kept.split_whitespace().collect())
}

/// The one call in `whole` that hands back the old value of its place.
fn handing_back(whole: &ast::Expr, source: &str) -> Option<HandingBack> {
    let mut found = whole.syntax().descendants().filter_map(|node| {
        if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
            let name = call.name_ref()?.text().to_string();
            let mut arguments = call.arg_list()?.args();
            let argument = arguments.next()?;
            let ordering = arguments.next();
            let place = place(&call.receiver()?)?;
            let of_an_atomic = ordering.is_some_and(|ordering| match ordering {
                ast::Expr::PathExpr(path) => {
                    last_segment(&path).is_some_and(|name| ORDERINGS.contains(&name.as_str()))
                }
                _ => false,
            });
            let hands_back = if name == "replace" {
                !of_an_atomic && call.arg_list()?.args().count() == 1 && is_a_slot(&place, source)
            } else {
                of_an_atomic && (name == "swap" || FETCHES.contains(&name.as_str()))
            };
            return hands_back.then_some(HandingBack {
                call: node,
                place,
                argument,
            });
        }
        let call = ast::CallExpr::cast(node.clone())?;
        let callee = compact(call.expr()?.syntax());
        if !["mem::replace", "std::mem::replace", "core::mem::replace"].contains(&callee.as_str()) {
            return None;
        }
        let mut arguments = call.arg_list()?.args();
        let (Some(slot), Some(argument), None) =
            (arguments.next(), arguments.next(), arguments.next())
        else {
            return None;
        };
        // `&mut self.a`, or a parameter that is the reference.
        let slot = match slot {
            ast::Expr::RefExpr(slot) => {
                slot.mut_token()?;
                slot.expr()?
            }
            other => other,
        };
        Some(HandingBack {
            call: node,
            place: place(&slot)?,
            argument,
        })
    });
    let (Some(only), None) = (found.next(), found.next()) else {
        return None;
    };
    Some(only)
}

/// `self.a` or a parameter.
fn place(expression: &ast::Expr) -> Option<String> {
    let mut inner = expression.clone();
    loop {
        match inner {
            ast::Expr::FieldExpr(field) => inner = field.expr()?,
            ast::Expr::PathExpr(ref path) => {
                let name = path.syntax().text().to_string();
                return name
                    .starts_with(|first: char| first.is_ascii_lowercase() || first == '_')
                    .then(|| compact(expression.syntax()));
            }
            _ => return None,
        }
    }
}

/// Whether every declaration of the place's name in the owner's file is an
/// `Option`, a `Cell` or a `RefCell`: `HashSet::replace` returns what it finds
/// for its argument, `str::replace` a new text.
fn is_a_slot(place: &str, source: &str) -> bool {
    let name = place.rsplit('.').next().unwrap_or(place);
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mut declared = 0;
    for (at, _) in source.match_indices(name) {
        let after = source[at + name.len()..].trim_start();
        if source[..at].ends_with(is_word) || after.starts_with("::") {
            continue;
        }
        let Some(written) = after.strip_prefix(':') else {
            continue;
        };
        let written = written.trim_start();
        // `B { a: Some(1) }` gives a value, not a type.
        let kind = written
            .trim_start_matches('&')
            .trim_start_matches("mut ")
            .split('<')
            .next()
            .unwrap_or_default()
            .rsplit("::")
            .next()
            .unwrap_or_default()
            .trim();
        if ["Option", "Cell", "RefCell"].contains(&kind) {
            declared += 1;
        } else if written.starts_with(['&', '[', '('])
            || ["Set", "String", "Vec", "Map", "str"]
                .iter()
                .any(|other| kind.ends_with(other))
        {
            return false;
        }
    }
    declared == 1
}

fn last_segment(path: &ast::PathExpr) -> Option<String> {
    Some(path.path()?.segment()?.name_ref()?.text().to_string())
}

fn starts_upper(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_uppercase())
}

/// The names of the locals and statics `node` reads, not those of variants
/// (`None`, `Some`).
fn names_in(node: &SyntaxNode) -> BTreeSet<String> {
    node.descendants()
        .filter_map(ast::PathExpr::cast)
        .map(|path| path.syntax().text().to_string())
        .filter(|name| {
            !name.contains("::")
                && !(starts_upper(name) && name.contains(|ch: char| ch.is_ascii_lowercase()))
        })
        .collect()
}

/// The parts of a statement in the order they run: the operands of a standard
/// assertion, or the expression itself.
fn operands(value: &ast::Expr) -> Option<Vec<ast::Expr>> {
    let ast::Expr::MacroExpr(call) = value else {
        return (!value
            .syntax()
            .descendants()
            .any(|node| ast::MacroCall::can_cast(node.kind())))
        .then(|| vec![value.clone()]);
    };
    let call = call.macro_call()?;
    let name = call.path()?.syntax().text().to_string();
    if !STANDARD_ASSERTIONS.contains(&name.as_str()) {
        return None;
    }
    let arguments = call.token_tree()?.syntax().text().to_string();
    let ast::Expr::CallExpr(read) = parse_clean_expression(&format!("operands{arguments}"))? else {
        return None;
    };
    // A format argument or a nested `vec![..]` is not read.
    let read: Vec<ast::Expr> = read.arg_list()?.args().collect();
    (!read.iter().any(|operand| {
        operand
            .syntax()
            .descendants()
            .any(|node| ast::MacroCall::can_cast(node.kind()))
            || operand.syntax().text().to_string().contains('{')
    }))
    .then_some(read)
}

/// Whether what `part` holds outside `call` reads no place that the call wrote:
/// no name of `before`, and no function that could read one unseen. What stands
/// left of the call and does not contain it ran earlier.
fn reads_no_place(
    part: &SyntaxNode,
    call: Option<&SyntaxNode>,
    before: &BTreeSet<String>,
) -> Option<bool> {
    for node in part.descendants() {
        if let Some(call) = call {
            let range = node.text_range();
            if call.text_range().contains_range(range) || range.end() <= call.text_range().start() {
                continue;
            }
        }
        let Some(expression) = ast::Expr::cast(node) else {
            continue;
        };
        let reads_none = match &expression {
            ast::Expr::Literal(_)
            | ast::Expr::BinExpr(_)
            | ast::Expr::CastExpr(_)
            | ast::Expr::FieldExpr(_)
            | ast::Expr::ParenExpr(_)
            | ast::Expr::PrefixExpr(_)
            | ast::Expr::RefExpr(_)
            | ast::Expr::TupleExpr(_)
            | ast::Expr::ArrayExpr(_) => true,
            ast::Expr::PathExpr(path) => {
                let name = path.syntax().text().to_string();
                !before.contains(&name) && (starts_upper(&name) || !name.contains("::"))
            }
            ast::Expr::CallExpr(other) => match other.expr()? {
                // A constructor around the result, not around a borrow.
                ast::Expr::PathExpr(callee) => {
                    last_segment(&callee).is_some_and(|name| starts_upper(&name))
                }
                _ => false,
            },
            // A method on the result or a literal.
            ast::Expr::MethodCallExpr(method) => {
                let mut receiver = method.receiver()?;
                loop {
                    if call.is_some_and(|call| receiver.syntax() == call) {
                        break true;
                    }
                    receiver = match receiver {
                        ast::Expr::MethodCallExpr(inner) => inner.receiver()?,
                        ast::Expr::FieldExpr(inner) => inner.expr()?,
                        ast::Expr::ParenExpr(inner) => inner.expr()?,
                        ast::Expr::Literal(_) => break true,
                        ast::Expr::PathExpr(path) => {
                            let name = path.syntax().text().to_string();
                            break !before.contains(&name) && !starts_upper(&name);
                        }
                        _ => break false,
                    };
                }
            }
            _ => false,
        };
        if !reads_none {
            return Some(false);
        }
    }
    Some(true)
}

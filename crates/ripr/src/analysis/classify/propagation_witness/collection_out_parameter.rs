//! Free-function out-parameter alias for a pushed collection (#11402).
//!
//! `pub fn log_line(buf: &mut Vec<String>, msg: &str) { buf.push(..); }` is
//! called by a test as `let mut b = Vec::new(); log_line(&mut b, "hi");
//! assert_eq!(b.len(), 1);`. The pushed value lands in `b`, so the changed
//! value is followed to something the test holds, even though a count read
//! cannot tell a changed pushed value apart.
//!
//! For count-only reads this module says the value is followed. It grants no assertion
//! strength: a count read stays a weak check. Every link must be exact, and
//! anything else fails closed:
//! - the owner is a plain free function (not async, const, unsafe, generic
//!   or a method, read from its full declaration)
//!   whose only statement is one unconditional `receiver.push(..)` into a
//!   `&mut Vec<..>` or `&mut String` parameter;
//! - the test's only attribute is a plain `#[test]`, and at its top level
//!   binds `let mut b = Vec::new();` (or `String::new()`, or a `default()`),
//!   then calls the owner exactly once, resolved to the owner and not a
//!   namesake, with `&mut b` at the pushed parameter's position;
//! - no other statement mentions `b` before the call, no other argument
//!   mentions it, and after the call every statement that mentions `b` is a
//!   recorded `assert!`, `assert_eq!` or `assert_ne!` whose every mention of
//!   `b` is `b.len()` or `b.is_empty()`, and the body's tail expression
//!   does not mention `b`. Any other read may already check the contents,
//!   so it is not a count witness.
//!
//! #17496 also admits an independent exact literal-vector comparison for
//! a nonempty sequence of unconditional pushes into a primitive integer vector.

use crate::analysis::classify::OwnerPinSyntax;
use crate::analysis::classify::call_identity::{CallTarget, shared_owner_call_identity};
use crate::analysis::classify::targeted_free_call_reaches_owner;
use crate::analysis::facts::OracleFact;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, SyntaxToken,
    ast::{self, HasArgList, HasAttrs, HasGenericArgs, HasGenericParams, HasName},
};

mod agreeing_payload;
pub(in crate::analysis) use agreeing_payload::pushed_payload_agrees_at_every_call;

/// Whether `test` follows the value the owner pushes into `receiver` to a
/// local it holds and reads only through its length, under the rules above.
pub(in crate::analysis) fn test_counts_pushed_collection_argument(
    receiver: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
    test: &TestSummary,
    syntax: &OwnerPinSyntax,
) -> bool {
    followed_by_count(receiver, owner, index, test, syntax).is_some()
}

/// Whether `test` is followed under the rules above and one of its count
/// reads pins the single push: `assert_eq!(b.len(), N)` (either order) with
/// a positive integer `N`. One push into a fresh, empty local leaves it
/// non-empty, and a deleted push leaves it empty, so such a read notices the
/// deletion. It still cannot tell a changed pushed value apart. Only this
/// exact equality pins: both the diff side and the repository side grade it
/// a strong exact check, so they agree that the deletion is noticed. A
/// boolean read such as `assert!(!b.is_empty())` grades weaker there, so it
/// pins nothing here either.
pub(in crate::analysis) fn test_count_pins_pushed_collection(
    receiver: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
    test: &TestSummary,
    syntax: &OwnerPinSyntax,
) -> bool {
    followed_by_count(receiver, owner, index, test, syntax)
        .is_some_and(|reads| reads.iter().any(|read| read.pins_push))
}

/// Whether `assertion` is one of `test`'s count reads that pins the single
/// push (see [`test_count_pins_pushed_collection`]). The one rule both the
/// diff-side deleted-call probe and the repository-side call-presence seam
/// read, so they grade a deleted push the same way.
pub(in crate::analysis) fn assertion_pins_pushed_collection_count(
    receiver: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
    test: &TestSummary,
    assertion: &OracleFact,
    syntax: &OwnerPinSyntax,
) -> bool {
    // Cheap text gates first: this runs per (probe, test, assertion).
    if !assertion.text.contains(".len()") {
        return false;
    }
    followed_by_count(receiver, owner, index, test, syntax).is_some_and(|reads| {
        reads.iter().any(|read| {
            read.pins_push
                && read.line == assertion.line
                && read.text == compact(&assertion.text).trim_end_matches(';')
        })
    })
}

/// One count read of the followed local: its line, its compact text
/// without the trailing `;`, and whether it pins the single push.
struct CountRead {
    line: usize,
    text: String,
    pins_push: bool,
}

fn followed_by_count(
    receiver: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
    test: &TestSummary,
    syntax: &OwnerPinSyntax,
) -> Option<Vec<CountRead>> {
    let CollectionCall {
        parameter,
        statements,
        body,
        call_at,
        local,
        ..
    } = fresh_collection_call(receiver, owner, index, test, syntax)?;
    if parameter.pushes != 1 {
        return None;
    }
    // After the call, every mention is a count read inside a recorded check.
    // A final check written without `;` is the block's tail, not a
    // statement, so it is refused rather than left unread.
    if body
        .tail_expr()
        .is_some_and(|tail| mentions_word(tail.syntax(), &local) > 0)
    {
        return None;
    }
    let mut reads = Vec::new();
    let mut last_read = call_at;
    for (at, statement) in statements.iter().enumerate().skip(call_at + 1) {
        if mentions_word(statement.syntax(), &local) == 0 {
            continue;
        }
        let line = count_read_assertion(statement, &local, test, index, syntax)?;
        let text = compact(&statement.syntax().text().to_string())
            .trim_end_matches(';')
            .to_string();
        reads.push(CountRead {
            pins_push: pins_single_push(&text, &local),
            line,
            text,
        });
        last_read = at;
    }
    // Straight line up to the last read: nothing but the definition, the
    // call and the count reads, so no `return`, `?`, branch or other
    // statement can end the test before a read or stand between them.
    let straight = statements
        .get(..=last_read)?
        .iter()
        .enumerate()
        .all(|(at, statement)| {
            at == call_at
                || matches!(statement, ast::Stmt::LetStmt(definition)
                    if fresh_empty_definition(definition, &local, parameter.string))
                || (at > call_at && mentions_word(statement.syntax(), &local) > 0)
        });
    (!reads.is_empty() && straight).then_some(reads)
}

/// An exact contents assertion on a differently named local is a new payload
/// witness only when the paired pushes separate at this particular call, or
/// their primitive arithmetic is the same after an identity rewrite.
pub(in crate::analysis) fn pushed_payload_lacks_separating_input(
    before: Option<&str>,
    after: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
    tests: &[&TestSummary],
    syntax: &OwnerPinSyntax,
) -> bool {
    let Some(receiver) = super::direct_collection_mutation_receiver(after) else {
        return false;
    };
    if tests.is_empty() {
        return false;
    }
    let pair = before
        .and_then(|old| push_payload(old, receiver))
        .zip(push_payload(after, receiver));
    tests.iter().all(|test| {
        let Some(call) = fresh_collection_call(receiver, owner, index, test, syntax) else {
            return false;
        };
        let Some(vector) = call.parameter.contents_type.as_deref() else {
            return false;
        };
        if call.local == receiver
            || call.call_at != 1
            || !crate::analysis::classify::owner_pin::integer_vec_compares_by_value(
                vector, owner, index, syntax,
            )
        {
            return false;
        }
        let element = vector
            .strip_prefix("Vec<")
            .and_then(|rest| rest.strip_suffix('>'));
        !pair.as_ref().zip(element).is_some_and(|((old, new), ty)| {
            payloads_separate(old, new, ty, &call.call, owner, test, index) == Some(true)
        }) && test.assertions.iter().any(|assertion| {
            assertion_pins_vector_contents(receiver, owner, index, test, assertion, syntax, None)
        })
    })
}

fn push_payload(line: &str, receiver: &str) -> Option<ast::Expr> {
    let masked = crate::analysis::extract::mask_comments_and_strings(line);
    let text = masked.trim().trim_end_matches(';').trim();
    let expr = ast::Expr::parse(text, ra_ap_syntax::Edition::CURRENT)
        .ok()
        .ok()?;
    let ast::Expr::MethodCallExpr(push) = expr else {
        return None;
    };
    let ast::Expr::PathExpr(path) = push.receiver()? else {
        return None;
    };
    if path.path()?.as_single_name_ref()?.text() != receiver
        || push.name_ref()?.text() != "push"
        || push.generic_arg_list().is_some()
        || push.attrs().next().is_some()
    {
        return None;
    }
    let args = push.arg_list()?;
    let mut args = args.args();
    let payload = args.next()?;
    args.next().is_none().then_some(payload)
}

fn payloads_separate(
    old: &ast::Expr,
    new: &ast::Expr,
    ty: &str,
    call: &ast::CallExpr,
    owner: &FunctionSummary,
    test: &TestSummary,
    index: &RustIndex,
) -> Option<bool> {
    let function = index
        .source_syntax
        .get(index, &owner.file)?
        .declaration(owner)?;
    let inputs = PayloadInputs::for_call(&function, call, ty, test, index)?;
    let old = arithmetic_payload(old, ty, &inputs.parameters)?;
    let new = arithmetic_payload(new, ty, &inputs.parameters)?;
    // Retain the neutral-rewrite control for a wrong or omitted push.
    if old == new {
        return Some(true);
    }
    Some(inputs.fold(&old)? != inputs.fold(&new)?)
}

struct PayloadInputs<'a> {
    ty: &'a str,
    parameters: std::collections::BTreeMap<String, Option<i128>>,
    values: std::collections::BTreeMap<String, i128>,
}

impl<'a> PayloadInputs<'a> {
    fn for_call(
        function: &ast::Fn,
        call: &ast::CallExpr,
        ty: &'a str,
        test: &TestSummary,
        index: &RustIndex,
    ) -> Option<Self> {
        let mut parameters = std::collections::BTreeMap::new();
        for (param, arg) in function.param_list()?.params().zip(call.arg_list()?.args()) {
            if param.attrs().next().is_some() || arg.attrs().next().is_some() {
                return None;
            }
            if param.ty()?.syntax().text() == ty
                && let ast::Pat::IdentPat(pattern) = param.pat()?
                && pattern.mut_token().is_none()
                && pattern.ref_token().is_none()
                && pattern.pat().is_none()
            {
                let value =
                    pushed_integer_argument(&arg, test, index).and_then(|n| i128::try_from(n).ok());
                parameters.insert(pattern.name()?.text().to_string(), value);
            }
        }
        let values = parameters
            .iter()
            .filter_map(|(name, value)| Some((name.clone(), (*value)?)))
            .collect();
        Some(Self {
            ty,
            parameters,
            values,
        })
    }
    fn fold(&self, expression: &str) -> Option<i128> {
        crate::analysis::test_grip_evidence::fold_integer_payload(expression, &self.values, self.ty)
    }
    fn value(&self, expr: &ast::Expr) -> Option<i128> {
        self.fold(&arithmetic_payload(expr, self.ty, &self.parameters)?)
    }
}

/// Retain only built-in arithmetic over parameters having the vector's exact
/// integer type and integer literals. Canonical decimal literals and grouping
/// preserve equivalent Rust spellings. Every other expression stays unread.
fn arithmetic_payload(
    expr: &ast::Expr,
    ty: &str,
    inputs: &std::collections::BTreeMap<String, Option<i128>>,
) -> Option<String> {
    if expr.attrs().next().is_some() {
        return None;
    }
    match expr {
        ast::Expr::Literal(literal) => {
            let ast::LiteralKind::IntNumber(n) = literal.kind() else {
                return None;
            };
            if n.suffix().is_some_and(|suffix| suffix != ty) {
                return None;
            }
            Some(n.value().ok()?.to_string())
        }
        ast::Expr::PathExpr(path) => {
            let name = path.path()?.as_single_name_ref()?.text().to_string();
            inputs.contains_key(&name).then_some(name)
        }
        ast::Expr::ParenExpr(paren) => arithmetic_payload(&paren.expr()?, ty, inputs),
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Neg) => Some(
            format!("(-{})", arithmetic_payload(&prefix.expr()?, ty, inputs)?),
        ),
        ast::Expr::BinExpr(binary) => {
            let ast::BinaryOp::ArithOp(op) = binary.op_kind()? else {
                return None;
            };
            let left = arithmetic_payload(&binary.lhs()?, ty, inputs)?;
            let right = arithmetic_payload(&binary.rhs()?, ty, inputs)?;
            match op {
                ast::ArithOp::Mul if right == "1" => Some(left),
                ast::ArithOp::Mul if left == "1" => Some(right),
                ast::ArithOp::Add | ast::ArithOp::Sub if right == "0" => Some(left),
                ast::ArithOp::Add if left == "0" => Some(right),
                ast::ArithOp::Add
                | ast::ArithOp::Sub
                | ast::ArithOp::Mul
                | ast::ArithOp::Div
                | ast::ArithOp::Rem => Some(format!("({left} {op} {right})")),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Read a literal, or a literal constant declared alongside this exact test.
/// A name imported from elsewhere or shadowed by an item inside the test
/// supplies no nonzero witness.
fn pushed_integer_argument(arg: &ast::Expr, test: &TestSummary, index: &RustIndex) -> Option<u128> {
    fn integer(expr: &ast::Expr) -> Option<u128> {
        let ast::Expr::Literal(literal) = expr else {
            return None;
        };
        let ast::LiteralKind::IntNumber(number) = literal.kind() else {
            return None;
        };
        number.value().ok()
    }
    if let Some(value) = integer(arg) {
        return Some(value);
    }
    let ast::Expr::PathExpr(path) = arg else {
        return None;
    };
    let name = path.path()?.as_single_name_ref()?.text().to_string();
    let tree = index.source_syntax.get(index, &test.file)?.tree()?;
    let mut functions = tree
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|item| item.name().is_some_and(|found| found.text() == test.name));
    let function = functions.next()?;
    if functions.next().is_some()
        || function
            .body()?
            .syntax()
            .descendants()
            .filter_map(ast::Item::cast)
            .any(|item| !matches!(item, ast::Item::MacroCall(call) if call.path().is_some_and(|path| matches!(path.syntax().text().to_string().as_str(), "assert_eq" | "assert_ne" | "assert" | "vec" | "format"))))
    {
        return None;
    }
    let scope = function.syntax().parent()?;
    let mut declarations = scope
        .children()
        .filter_map(ast::Const::cast)
        .filter(|item| {
            item.name()
                .is_some_and(|found| found.text() == name.as_str())
        });
    let item = declarations.next()?;
    if declarations.next().is_some() || item.attrs().next().is_some() {
        return None;
    }
    integer(&item.body()?)
}

/// The concrete edit selects the alternatives an exact test assertion can
/// distinguish. An inventory entry knows the present push and its omission.
pub(in crate::analysis) struct VectorPushComparison<'a> {
    line: usize,
    change: PushChange<'a>,
    compares_omission: bool,
}

enum PushChange<'a> {
    Replacement(Option<&'a str>),
    Addition,
    Removal(&'a str),
    Inventory,
}

impl<'a> VectorPushComparison<'a> {
    pub(in crate::analysis) fn diff(
        probe: &'a crate::domain::Probe,
        sole_old: Option<&'a str>,
        removes_unpaired: bool,
    ) -> Self {
        let change = match (probe.before.as_deref(), probe.after.as_deref()) {
            (Some(old), None) => PushChange::Removal(old),
            (None, Some(_)) if sole_old.is_none() && !removes_unpaired => PushChange::Addition,
            _ => PushChange::Replacement(sole_old),
        };
        Self {
            line: probe.location.line,
            change,
            compares_omission: probe.family == crate::domain::ProbeFamily::CallDeletion,
        }
    }

    pub(in crate::analysis) fn inventory(line: usize, compares_omission: bool) -> Self {
        Self {
            line,
            change: PushChange::Inventory,
            compares_omission,
        }
    }

    /// None means the owner or changed slot could not be placed. A known
    /// length or element mismatch can disprove a variant even when another
    /// element is opaque. An unproved mismatch supplies no refusal.
    fn expectation_can_hold(
        &self,
        expected: &str,
        call: &CollectionCall,
        receiver: &str,
        owner: &FunctionSummary,
        test: &TestSummary,
        index: &RustIndex,
    ) -> Option<bool> {
        let element = call
            .parameter
            .contents_type
            .as_deref()?
            .strip_prefix("Vec<")?
            .strip_suffix('>')?;
        let snapshot = index.source_syntax.get(index, &owner.file)?;
        let function = snapshot.declaration(owner)?;
        let inputs = PayloadInputs::for_call(&function, &call.call, element, test, index)?;
        let literal = compact(expected);
        let list = literal
            .strip_prefix("vec![")?
            .strip_suffix(']')?
            .trim_end_matches(',');
        let expected: Vec<_> = list
            .split(',')
            .map(|number| {
                crate::analysis::test_grip_evidence::fold_integer_payload(
                    number,
                    &std::collections::BTreeMap::new(),
                    element,
                )
            })
            .collect();
        let matches = |values: &[Option<i128>]| {
            values.len() == expected.len()
                && values.iter().zip(&expected).all(|(value, want)| {
                    value.zip(*want).is_none_or(|(actual, want)| actual == want)
                })
        };
        let mut values = Vec::new();
        let mut lines = Vec::new();
        for statement in function.body()?.stmt_list()?.statements() {
            let ast::Expr::MethodCallExpr(push) = statement_expression(&statement)? else {
                return None;
            };
            let payload = push.arg_list()?.args().next()?;
            values.push(inputs.value(&payload));
            lines.push(snapshot.line(push.syntax().text_range().start()));
        }
        if matches(&values) {
            return Some(true);
        }
        let old_value = |line| push_payload(line, receiver).map(|expr| inputs.value(&expr));
        if let PushChange::Removal(old) = self.change {
            let at = lines.partition_point(|line| *line < self.line);
            values.insert(at, old_value(old)?);
            return Some(matches(&values));
        }
        let mut candidates = lines
            .iter()
            .enumerate()
            .filter_map(|(i, line)| (*line == self.line).then_some(i));
        let at = candidates.next()?;
        if candidates.next().is_some() {
            return None;
        }
        if let PushChange::Replacement(old) = self.change {
            values[at] = old_value(old?)?;
            if matches(&values) {
                return Some(true);
            }
        }
        if self.compares_omission || matches!(self.change, PushChange::Addition) {
            values.remove(at);
            return Some(matches(&values));
        }
        Some(false)
    }
}

/// An exact equality on the local is also an observation of the contents.
pub(super) fn assertion_pins_vector_contents(
    receiver: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
    test: &TestSummary,
    assertion: &OracleFact,
    syntax: &OwnerPinSyntax,
    edit: Option<&VectorPushComparison<'_>>,
) -> bool {
    use crate::analysis::classify::reveal::assertion_comparison_operands;
    if !assertion.text.trim_start().starts_with("assert_eq!") {
        return false;
    }
    let Some([left, right]) = assertion_comparison_operands(&assertion.text) else {
        return false;
    };
    let shape = |name: &str, expected: &str| {
        super::is_bare_ident(name.trim())
            && name.trim() != receiver
            && super::collection_argument::literal_vec(expected)
            && compact(expected) != "vec![]"
    };
    let (local, expected) = if shape(left, right) {
        (left.trim(), right)
    } else if shape(right, left) {
        (right.trim(), left)
    } else {
        return false;
    };
    if !syntax.admits(test, assertion, index)
        || !["assert_eq", "vec"].iter().all(|name| {
            syntax.targeted_macro_binding_is_unambiguous(test, assertion.line, name, index)
        })
    {
        return false;
    }
    let Some(call) = fresh_collection_call(receiver, owner, index, test, syntax) else {
        return false;
    };
    let Some(vector_type) = call.parameter.contents_type.as_deref() else {
        return false;
    };
    if call.local != local || call.call_at != 1 {
        return false;
    }
    // No intervening statement can replace the local, escape the test, or
    // borrow the pushed vector before the comparison.
    let Some(read) = call.statements.get(call.call_at + 1) else {
        return false;
    };
    let at = usize::from(read.syntax().text_range().start());
    let same_assertion = test.start_line + test.body[..at].matches('\n').count() == assertion.line
        && compact(&read.syntax().text().to_string()).trim_end_matches(';')
            == compact(&assertion.text).trim_end_matches(';');
    same_assertion
        && call.call.arg_list().is_some_and(|args| {
            args.args().enumerate().all(|(at, arg)| {
                at == call.parameter.at
                    || (arg.attrs().next().is_none()
                        && matches!(arg, ast::Expr::Literal(_) | ast::Expr::PathExpr(_)))
            })
        })
        && crate::analysis::classify::owner_pin::integer_vec_compares_by_value(
            vector_type,
            owner,
            index,
            syntax,
        )
        && edit.is_none_or(|edit| {
            edit.expectation_can_hold(expected, &call, receiver, owner, test, index) != Some(false)
        })
}

struct CollectionCall {
    local: String,
    parameter: PushedParameter,
    call_at: usize,
    call: ast::CallExpr,
    statements: Vec<ast::Stmt>,
    body: ast::StmtList,
}

fn fresh_collection_call(
    receiver: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
    test: &TestSummary,
    syntax: &OwnerPinSyntax,
) -> Option<CollectionCall> {
    // Cheap text gates first: this runs per (seam, related test).
    if owner.item.has_self_param
        || !owner.body.contains("&mut")
        || !test.body.contains("&mut")
        || test.assertions.is_empty()
        || !only_plain_test_attribute(test)
    {
        return None;
    }
    let function = index
        .source_syntax
        .get(index, &owner.file)?
        .declaration(owner)?;
    let parameter = pushed_parameter_of(receiver, &function)?;
    if [&owner.file, &test.file].into_iter().any(|file| {
        index.files().get(file).is_none_or(|facts| {
            crate::analysis::classify::out_parameter::file_shadows_buffer_types(&facts.source)
        })
    }) {
        return None;
    }
    let tree = parse_clean_source_file(&test.body)?.tree();
    let function = tree.syntax().descendants().find_map(ast::Fn::cast)?;
    let body = function.body()?.stmt_list()?;
    // An inner attribute (`#![cfg(..)]`) may remove the whole body.
    if body.attrs().next().is_some() {
        return None;
    }
    let statements: Vec<ast::Stmt> = body.statements().collect();
    // The one top-level call of the owner, with `&mut <local>` at the pushed
    // parameter's position.
    let calls: Vec<(usize, ast::CallExpr)> = statements
        .iter()
        .enumerate()
        .filter_map(|(at, statement)| match statement_expression(statement)? {
            ast::Expr::CallExpr(call) => Some((at, call)),
            _ => None,
        })
        .filter(|(_, call)| call_last_segment(call).is_some_and(|name| name == owner.name))
        .collect();
    let [(call_at, call)] = calls.as_slice() else {
        return None;
    };
    if call.attrs().next().is_some() || mentions_word(function.syntax(), &owner.name) != 1 {
        return None;
    }
    if !call_resolves_to_owner(call, owner, index, test, syntax) {
        return None;
    }
    let arguments: Vec<ast::Expr> = call.arg_list()?.args().collect();
    if arguments.len() != parameter.count {
        return None;
    }
    let ast::Expr::RefExpr(argument) = arguments.get(parameter.at)? else {
        return None;
    };
    if argument.mut_token().is_none() || argument.raw_token().is_some() {
        return None;
    }
    let ast::Expr::PathExpr(path) = argument.expr()? else {
        return None;
    };
    let local = compact(&path.syntax().text().to_string());
    if !super::is_bare_ident(&local)
        || arguments
            .iter()
            .enumerate()
            .any(|(at, other)| at != parameter.at && mentions_word(other.syntax(), &local) > 0)
    {
        return None;
    }
    // Before the call, only the binding's own fresh, empty definition.
    let before: Vec<&ast::Stmt> = statements
        .get(..*call_at)?
        .iter()
        .filter(|statement| mentions_word(statement.syntax(), &local) > 0)
        .collect();
    let [ast::Stmt::LetStmt(definition)] = before.as_slice() else {
        return None;
    };
    if !fresh_empty_definition(definition, &local, parameter.string) {
        return None;
    }
    Some(CollectionCall {
        local,
        parameter,
        call_at: *call_at,
        call: call.clone(),
        statements,
        body,
    })
}

/// Whether the compact read `text` is `assert_eq!(b.len(), N)` (either
/// order) with a positive integer literal `N`.
fn pins_single_push(text: &str, local: &str) -> bool {
    let positive = |literal: &str| {
        !literal.is_empty()
            && literal.bytes().all(|byte| byte.is_ascii_digit())
            && literal.bytes().any(|byte| byte != b'0')
    };
    let count = format!("{local}.len()");
    let Some(operands) = text
        .strip_prefix("assert_eq!(")
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return false;
    };
    match operands.split_once(',') {
        Some((left, right)) if left == count => positive(right),
        Some((left, right)) if right == count => positive(left),
        _ => false,
    }
}

/// The pushed parameter's position, the parameter count, and whether the
/// parameter is a `String` (else a `Vec`).
struct PushedParameter {
    at: usize,
    count: usize,
    string: bool,
    contents_type: Option<String>,
    pushes: usize,
}

/// Whether the innermost function in `source` that holds `byte_offset` is a
/// plain free function whose only statement is one unconditional
/// `receiver.push(..)` into its own `&mut Vec<..>` or `&mut String`
/// parameter, by the same rule the propagation rule applies to the owner;
/// `Some(true)` for a `String` parameter, `Some(false)` for a `Vec`. The
/// test stub reads this, so a stub writes the contents check only for the
/// owner shape the rule follows.
pub(in crate::analysis) fn sole_pushed_buffer_at(
    source: &str,
    byte_offset: usize,
    receiver: &str,
) -> Option<bool> {
    let offset = ra_ap_syntax::TextSize::try_from(byte_offset).ok()?;
    let function = parse_clean_source_file(source)?
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| function.syntax().text_range().contains_inclusive(offset))
        .max_by_key(|function| function.syntax().text_range().start())?;
    pushed_parameter_of(receiver, &function)
        .filter(|parameter| parameter.pushes == 1)
        .map(|parameter| parameter.string)
}

fn pushed_parameter_of(receiver: &str, function: &ast::Fn) -> Option<PushedParameter> {
    if function.async_token().is_some()
        || function.unsafe_token().is_some()
        || function.gen_token().is_some()
        || function.const_token().is_some()
        || function.generic_param_list().is_some()
        || function.where_clause().is_some()
        || function.param_list()?.self_param().is_some()
    {
        return None;
    }
    let parameters: Vec<ast::Param> = function.param_list()?.params().collect();
    let at = parameters.iter().position(|parameter| {
        matches!(parameter.pat(), Some(ast::Pat::IdentPat(pattern))
            if pattern.name().is_some_and(|name| name.text() == receiver)
                && pattern.ref_token().is_none()
                && pattern.mut_token().is_none()
                && pattern.pat().is_none())
    })?;
    let ast::Type::RefType(reference) = parameters.get(at)?.ty()? else {
        return None;
    };
    if reference.mut_token().is_none() || reference.lifetime().is_some() {
        return None;
    }
    let ast::Type::PathType(pointee) = reference.ty()? else {
        return None;
    };
    let pointee = compact(&pointee.syntax().text().to_string());
    let string = if pointee == "String" {
        true
    } else if pointee.starts_with("Vec<") && pointee.ends_with('>') {
        false
    } else {
        return None;
    };
    // Each statement is an unconditional push into this same parameter.
    let body = function.body()?.stmt_list()?;
    if body.tail_expr().is_some() {
        return None;
    }
    let mut pushes = 0;
    for statement in body.statements() {
        let ast::Expr::MethodCallExpr(push) = statement_expression(&statement)? else {
            return None;
        };
        if push.attrs().next().is_some()
            || push.name_ref()?.text() != "push"
            || push.generic_arg_list().is_some()
            || compact(&push.receiver()?.syntax().text().to_string()) != receiver
            || push.arg_list()?.args().count() != 1
            || push.arg_list()?.args().any(|argument| {
                mentions_word(argument.syntax(), receiver) > 0 || !straight_line_argument(&argument)
            })
        {
            return None;
        }
        pushes += 1;
    }
    if pushes == 0 {
        return None;
    }
    Some(PushedParameter {
        at,
        count: parameters.len(),
        string,
        contents_type: (!string && body.attrs().next().is_none()).then_some(pointee),
        pushes,
    })
}

/// Whether the pushed argument always finishes and reaches the push: no
/// `return`, `?`, `break`, `continue`, `.await`, `yield` or `let`, and no
/// macro, closure, block, `if`, `match` or loop whose contents could skip or
/// replace the push. Plain values, paths, field reads, operators and calls
/// remain; a call that panics fails the test instead of skipping the push.
fn straight_line_argument(argument: &ast::Expr) -> bool {
    std::iter::once(argument.syntax().clone())
        .chain(argument.syntax().descendants())
        .all(|node| {
            !matches!(
                node.kind(),
                SyntaxKind::RETURN_EXPR
                    | SyntaxKind::TRY_EXPR
                    | SyntaxKind::BREAK_EXPR
                    | SyntaxKind::CONTINUE_EXPR
                    | SyntaxKind::AWAIT_EXPR
                    | SyntaxKind::YIELD_EXPR
                    | SyntaxKind::YEET_EXPR
                    | SyntaxKind::BECOME_EXPR
                    | SyntaxKind::LET_EXPR
                    | SyntaxKind::MACRO_EXPR
                    | SyntaxKind::MACRO_CALL
                    | SyntaxKind::CLOSURE_EXPR
                    | SyntaxKind::BLOCK_EXPR
                    | SyntaxKind::IF_EXPR
                    | SyntaxKind::MATCH_EXPR
                    | SyntaxKind::LOOP_EXPR
                    | SyntaxKind::WHILE_EXPR
                    | SyntaxKind::FOR_EXPR
                    | SyntaxKind::ERROR
            )
        })
}

/// The test's own attributes, read from the full declaration, are exactly
/// one plain `#[test]`: a `cfg`-gated, ignored, panic-expecting or
/// otherwise wrapped test may never run the read, and an `async` test needs
/// another harness attribute. No recorded attribute (the lexical fallback)
/// is refused too.
fn only_plain_test_attribute(test: &TestSummary) -> bool {
    matches!(&*test.attrs, [only] if compact(only) == "#[test]")
}

fn call_last_segment(call: &ast::CallExpr) -> Option<String> {
    let ast::Expr::PathExpr(path) = call.expr()? else {
        return None;
    };
    let spelled = compact(&path.syntax().text().to_string());
    spelled.rsplit("::").next().map(str::to_string)
}

/// The spelled path settles on the owner: the targeted free-call authority,
/// and the same-named-rival identity when the index has rivals.
fn call_resolves_to_owner(
    call: &ast::CallExpr,
    owner: &FunctionSummary,
    index: &RustIndex,
    test: &TestSummary,
    syntax: &OwnerPinSyntax,
) -> bool {
    let Some(ast::Expr::PathExpr(path)) = call.expr() else {
        return false;
    };
    let spelled = compact(&path.syntax().text().to_string());
    let mut segments: Vec<String> = spelled.split("::").map(str::to_string).collect();
    if segments.pop().as_deref() != Some(owner.name.as_str())
        || segments
            .iter()
            .any(|segment| !super::is_bare_ident(segment))
    {
        return false;
    }
    let prefix = (!segments.is_empty()).then(|| format!("{}::", segments.join("::")));
    targeted_free_call_reaches_owner(test, owner, prefix.as_deref(), index, syntax)
        && shared_owner_call_identity(index, owner).is_none_or(|identity| {
            identity.resolve_call(test, index, &segments) == CallTarget::Owner
        })
}

/// `let mut <local> = Vec::new();` (or `String::new()` for a `String`
/// parameter, or either's `default()`), with no type, pattern or `else`.
fn fresh_empty_definition(definition: &ast::LetStmt, local: &str, string: bool) -> bool {
    let Some(ast::Pat::IdentPat(pattern)) = definition.pat() else {
        return false;
    };
    let constructor = definition
        .initializer()
        .map(|initializer| compact(&initializer.syntax().text().to_string()));
    let expected: &[&str] = if string {
        &["String::new()", "String::default()"]
    } else {
        &["Vec::new()", "Vec::default()"]
    };
    pattern.name().is_some_and(|name| name.text() == local)
        && pattern.mut_token().is_some()
        && pattern.ref_token().is_none()
        && pattern.pat().is_none()
        && definition.ty().is_none()
        && definition.let_else().is_none()
        && definition.attrs().next().is_none()
        && constructor.is_some_and(|constructor| expected.contains(&constructor.as_str()))
}

/// The line of a statement that is one recorded, admitted `assert!`,
/// `assert_eq!` or `assert_ne!` whose every mention of `local` is
/// `local.len()` or `local.is_empty()`; `None` for any other statement.
fn count_read_assertion(
    statement: &ast::Stmt,
    local: &str,
    test: &TestSummary,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> Option<usize> {
    // An attribute on the check (`#[cfg(any())] assert_eq!(..)`) may
    // remove it.
    if statement
        .syntax()
        .descendants()
        .any(|node| node.kind() == SyntaxKind::ATTR)
    {
        return None;
    }
    let Some(ast::Expr::MacroExpr(expression)) = statement_expression(statement) else {
        return None;
    };
    let call = expression.macro_call()?;
    let name = compact(&call.path()?.syntax().text().to_string());
    if !matches!(name.as_str(), "assert" | "assert_eq" | "assert_ne") {
        return None;
    }
    let text = compact(&statement.syntax().text().to_string());
    let line = test.start_line
        + test
            .body
            .get(..usize::from(statement.syntax().text_range().start()))
            .unwrap_or_default()
            .matches('\n')
            .count();
    let recorded = test.assertions.iter().any(|assertion| {
        assertion.line == line
            && compact(&assertion.text).trim_end_matches(';') == text.trim_end_matches(';')
            && syntax.admits(test, assertion, index)
            && syntax.targeted_macro_binding_is_unambiguous(test, line, &name, index)
    });
    (recorded && every_mention_counts(statement.syntax(), local)).then_some(line)
}

/// Whether each `local` token is followed by `.len()` or `.is_empty()`.
fn every_mention_counts(node: &SyntaxNode, local: &str) -> bool {
    let tokens: Vec<SyntaxToken> = node
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    tokens.iter().enumerate().all(|(at, token)| {
        if !is_word(token, local) {
            return true;
        }
        let next: Vec<&str> = tokens
            .iter()
            .skip(at + 1)
            .take(4)
            .map(SyntaxToken::text)
            .collect();
        let previous = at
            .checked_sub(1)
            .and_then(|before| tokens.get(before))
            .map(SyntaxToken::text);
        !matches!(previous, Some("." | "::" | "&" | "*"))
            && matches!(next.as_slice(), [".", "len" | "is_empty", "(", ")"])
    })
}

fn statement_expression(statement: &ast::Stmt) -> Option<ast::Expr> {
    match statement {
        ast::Stmt::ExprStmt(statement) => statement.expr(),
        _ => None,
    }
}

fn is_word(token: &SyntaxToken, word: &str) -> bool {
    token.kind() == SyntaxKind::IDENT
        && token.text().strip_prefix("r#").unwrap_or(token.text()) == word
}

fn mentions_word(node: &SyntaxNode, word: &str) -> usize {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| is_word(token, word))
        .count()
}

fn compact(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

#[cfg(test)]
mod tests;

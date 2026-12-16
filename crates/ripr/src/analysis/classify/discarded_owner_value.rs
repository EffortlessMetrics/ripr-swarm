//! #17327: a shared name is not an observation of a value the test dropped.
//!
//! A `return_value` probe is confirmed when an exact assertion shares an
//! identifier token with the changed expression (RIPR-SPEC-0094). For
//! `self.major >= 1 && self.pre.is_empty()` that token can name an input of
//! the owner rather than its result: a test that calls `v.is_stable()`,
//! discards the value with `let _ = ..`, and asserts `assert_eq!(v.major, 1)`
//! reads the receiver's field, which no version of `is_stable` changes. A
//! local the test happens to call `major` is the same coincidence.
//!
//! When the test calls the owner itself, the call's value is in the test's
//! hands, so an assertion can observe the changed return only through a call
//! of the owner or a local that may hold such a call's value when the
//! assertion runs. An assertion whose compared operands name neither keeps
//! its oracle strength but no longer confirms observation through the shared
//! name, so the finding reads `weakly_exposed` instead of `exposed`.
//!
//! A call of the owner is a method call `.owner(..)` on any receiver, a bare
//! `owner(..)`, or a path call qualified by the owner's own type, `Self`, or
//! a lowercase module segment. `Other::owner(..)` on another type, or a local
//! merely named `owner`, is not one.
//!
//! A local may hold the value when one of these stores, starting before the
//! assertion or inside a loop that also holds the assertion, takes from a
//! source that names an owner call or another such local:
//! - a `let` pattern, from its initializer;
//! - an assignment's place root (`r.major = ..`), from its right side;
//! - a method call's receiver root and every `&mut` argument root, from the
//!   call's arguments (`seen.push(v.is_stable())`,
//!   `record(&mut r, v.is_stable())`);
//! - a `for` pattern, from its iterable; an `if let`, `while let` or `match`
//!   pattern, from its scrutinee;
//! - a closure parameter, from the receiver and arguments of the call the
//!   closure is passed to (`xs.iter().map(|x| ..)`).
//!
//! A body the parser cannot read keeps today's reading, and an assertion
//! whose text the body does not hold exactly once is read with every store
//! counted. Whether a connected operand actually carries the value (masking,
//! discarding inside the assertion) stays with `owner_value_sink`, which the
//! predicate family uses (#14206). Scope: `return_value` probes, and
//! `field_construction` probes on a field of the record literal the owner
//! returns (#18807), and only tests related by a direct owner call whose body
//! spells a call of the owner. A test that reaches the owner through a helper
//! keeps today's token reading.
//!
//! #18807: the base of a struct update that sets every changed field itself
//! (`..p` in `Point { lift: 1, ..p }`) and a closure's own parameters
//! (`|p: Point| p.lift`) are not read as connections.
//!
//! Static evidence only: a connection says the syntax may carry the value,
//! not that the test would fail.

use super::super::rust_index::TestSummary;
use crate::analysis::extract::{assertion_oracle_text, mask_comments_and_strings};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::domain::{ProbeFamily, RelationReason};
use ra_ap_syntax::{AstNode, SyntaxNode, TextRange, TextSize, ast, ast::HasArgList, ast::HasName};
use std::collections::BTreeSet;

/// The changed owner as a test can call it.
#[derive(Clone, Copy)]
pub(super) struct OwnerName<'a> {
    /// The bare name (`is_stable`).
    pub(super) name: &'a str,
    /// The type of an associated function (`Version`), when known.
    pub(super) impl_type: Option<&'a str>,
}

/// Whether a token match from `assertion_text` must be withdrawn because the
/// assertion has no visible connection to an owner call `test` makes itself.
pub(super) fn token_match_misses_owner_value(
    family: &ProbeFamily,
    reason: RelationReason,
    test: &TestSummary,
    assertion_text: &str,
    owner: Option<OwnerName<'_>>,
    returned: ReturnedChange<'_>,
) -> bool {
    let value_family = match family {
        ProbeFamily::ReturnValue => true,
        ProbeFamily::FieldConstruction => returned.record_field,
        _ => false,
    };
    if !value_family || reason != RelationReason::DirectOwnerCall {
        return false;
    }
    let Some(owner) = owner.filter(|owner| !owner.name.is_empty()) else {
        return false;
    };
    let body = mask_comments_and_strings(&test.body);
    if !spells_owner_call(&body, owner) {
        return false;
    }
    let Some(operands) = assertion_oracle_text(assertion_text) else {
        return false;
    };
    let operands = cut_unread_parts(&operands, returned.fields);
    let operands = mask_comments_and_strings(&operands);
    if spells_owner_call(&operands, owner) {
        return false;
    }
    let Some(holders) = holders_at_assertion(&test.body, assertion_text, owner) else {
        return false;
    };
    !names_holder(&operands, &holders)
}

/// #18807: what the change sets in the record the owner returns.
#[derive(Clone, Copy)]
pub(super) struct ReturnedChange<'a> {
    /// A `field_construction` probe sets a field of the owner's returned
    /// record literal, so the test sees it only through the call's value.
    pub(super) record_field: bool,
    /// The fields of that record the change sets (`lift` for `lift: 0` to
    /// `lift: 1`). Empty when they are not known.
    pub(super) fields: &'a [String],
}

/// #18807: `operands` (an assertion macro call) with the parts that cannot
/// carry the changed fields blanked out, so neither an owner call nor a
/// holder is read there:
/// - the base of a struct update that sets every changed field itself
///   (`..p` in `Point { lift: 1, ..p }`), since the update takes only the
///   fields the literal does not name, when the base hands over one value's
///   fields as they are ([`whole_value_base`]);
/// - the parameters of a closure called on the spot, and the reads of them
///   in its body (`(|p: Point| p.lift)(..)`), since such a `p` is the
///   parameter, not the test's local of the same name. The parameters hold
///   the arguments, which are read as they are; an argument that makes a
///   call (outside a cut base) keeps today's reading, because the call may
///   reach the owner through a helper (`Point::default()`).
///
/// Text that does not parse is returned as it is (today's reading).
fn cut_unread_parts(operands: &str, fields: &[String]) -> String {
    let Some(ast::Expr::MacroExpr(invocation)) =
        super::owner_value_sink::parse_expression(operands)
    else {
        return operands.to_string();
    };
    let Some(arguments) = invocation
        .macro_call()
        .and_then(|call| super::owner_value_sink::macro_arguments(&call))
    else {
        return operands.to_string();
    };
    arguments
        .iter()
        .map(|argument| blank_unread(argument, fields))
        .collect::<Vec<_>>()
        .join(", ")
}

/// One compared operand with the parts [`cut_unread_parts`] names blanked.
fn blank_unread(operand: &str, fields: &[String]) -> String {
    let Some(parsed) = super::owner_value_sink::parse_expression(operand) else {
        return operand.to_string();
    };
    let origin = parsed.syntax().text_range().start();
    let mut ranges: Vec<TextRange> = parsed
        .syntax()
        .descendants()
        .filter_map(ast::RecordExpr::cast)
        .filter_map(|record| {
            let list = record.record_expr_field_list()?;
            let base = list.spread()?;
            let named: BTreeSet<String> = list
                .fields()
                .filter_map(|field| field.field_name())
                .map(|name| name.text().trim_start_matches("r#").to_string())
                .collect();
            (!fields.is_empty()
                && fields.iter().all(|field| named.contains(field))
                && whole_value_base(&base))
            .then(|| base.syntax().text_range())
        })
        .collect();
    let cut = ranges.clone();
    let outside_cut = |node: &SyntaxNode| {
        !cut.iter()
            .any(|range| range.contains_range(node.text_range()))
    };
    for call in parsed
        .syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
    {
        let mut callee = call.expr();
        while let Some(ast::Expr::ParenExpr(inner)) = callee {
            callee = inner.expr();
        }
        let (Some(ast::Expr::ClosureExpr(closure)), Some(arguments)) = (callee, call.arg_list())
        else {
            continue;
        };
        // The parameters hold the arguments. An argument that makes a call
        // may reach the owner through a helper this reading does not
        // follow, so its parameters keep today's reading.
        let argument_calls = arguments.syntax().descendants().any(|node| {
            (ast::CallExpr::can_cast(node.kind())
                || ast::MethodCallExpr::can_cast(node.kind())
                || ast::MacroCall::can_cast(node.kind()))
                && outside_cut(&node)
        });
        let (Some(params), Some(body)) = (closure.param_list(), closure.body()) else {
            continue;
        };
        if argument_calls {
            continue;
        }
        let names: BTreeSet<String> = pattern_names(params.syntax()).into_iter().collect();
        ranges.push(params.syntax().text_range());
        ranges.extend(
            body.syntax()
                .descendants()
                .filter_map(ast::PathExpr::cast)
                .filter(|path| {
                    root_local(&ast::Expr::PathExpr(path.clone()))
                        .is_some_and(|name| names.contains(&name))
                })
                .map(|path| path.syntax().text_range()),
        );
    }
    let mut text = operand.to_string();
    for range in ranges {
        let (Some(start), Some(end)) = (
            range.start().checked_sub(origin),
            range.end().checked_sub(origin),
        ) else {
            continue;
        };
        let (start, end) = (usize::from(start), usize::from(end));
        if end <= text.len() && text.is_char_boundary(start) && text.is_char_boundary(end) {
            text.replace_range(start..end, &" ".repeat(end - start));
        }
    }
    text
}

/// Whether an update base hands over one value's fields as they are: a
/// local, or a call or method chain whose arguments are all literals
/// (`p`, `origin_shift(3)`, `p.clone()`). A base that computes fields itself
/// (`Point { x: p.lift, ..p }`, `make(p.lift)`) may copy the changed field
/// into a field the update keeps, so it is not cut (#18879 review).
fn whole_value_base(base: &ast::Expr) -> bool {
    let literal_arguments = |arguments: Option<ast::ArgList>| {
        arguments.is_some_and(|list| {
            list.args()
                .all(|argument| matches!(argument, ast::Expr::Literal(_)))
        })
    };
    match base {
        ast::Expr::PathExpr(_) => true,
        ast::Expr::ParenExpr(inner) => inner.expr().is_some_and(|inner| whole_value_base(&inner)),
        ast::Expr::CallExpr(call) => {
            matches!(call.expr(), Some(ast::Expr::PathExpr(_)))
                && literal_arguments(call.arg_list())
        }
        ast::Expr::MethodCallExpr(call) => {
            call.receiver()
                .is_some_and(|receiver| whole_value_base(&receiver))
                && literal_arguments(call.arg_list())
        }
        _ => false,
    }
}

/// The locals that may hold an owner call's value where `assertion_text`
/// runs. `None` when the body does not parse.
fn holders_at_assertion(
    body: &str,
    assertion_text: &str,
    owner: OwnerName<'_>,
) -> Option<BTreeSet<String>> {
    let prefix = "fn ripr_body() {\n";
    let (parse, offset) = match parse_clean_source_file_memoized(body) {
        Some(parse) => (parse, 0),
        None => (
            parse_clean_source_file_memoized(&format!("{prefix}{body}\n}}"))?,
            prefix.len(),
        ),
    };
    let root = parse.tree().syntax().clone();
    let mut found = body.match_indices(assertion_text).map(|(at, _)| at);
    let assertion_at = match (found.next(), found.next()) {
        (Some(at), None) => TextSize::try_from(at + offset).ok(),
        _ => None,
    };
    let assertion_loops: Vec<SyntaxNode> = assertion_at
        .and_then(|at| root.token_at_offset(at).right_biased())
        .map(|token| token.parent_ancestors().filter(is_loop).collect())
        .unwrap_or_default();
    let reaches = |store: &SyntaxNode| match assertion_at {
        None => true,
        Some(at) => {
            store.text_range().start() < at
                || store
                    .ancestors()
                    .any(|ancestor| is_loop(&ancestor) && assertion_loops.contains(&ancestor))
        }
    };
    let stores: Vec<Store> = root
        .descendants()
        .filter(|node| reaches(node))
        .filter_map(Store::of)
        .collect();
    let mut holders = BTreeSet::new();
    loop {
        let before = holders.len();
        for store in &stores {
            let feeds = store.sources.iter().any(|source| {
                let text = mask_comments_and_strings(source);
                spells_owner_call(&text, owner) || names_holder(&text, &holders)
            });
            if feeds {
                holders.extend(store.targets.iter().cloned());
            }
        }
        if holders.len() == before {
            return Some(holders);
        }
    }
}

/// One place a value may flow into locals: the source texts and the local
/// names they may fill.
struct Store {
    sources: Vec<String>,
    targets: Vec<String>,
}

impl Store {
    fn of(node: SyntaxNode) -> Option<Self> {
        let text = |node: &SyntaxNode| node.text().to_string();
        if let Some(statement) = ast::LetStmt::cast(node.clone()) {
            return Some(Self {
                sources: vec![text(statement.initializer()?.syntax())],
                targets: pattern_names(statement.pat()?.syntax()),
            });
        }
        if let Some(binary) = ast::BinExpr::cast(node.clone()) {
            if !matches!(binary.op_kind(), Some(ast::BinaryOp::Assignment { .. })) {
                return None;
            }
            return Some(Self {
                sources: vec![text(binary.rhs()?.syntax())],
                targets: vec![root_local(&binary.lhs()?)?],
            });
        }
        if let Some(each) = ast::ForExpr::cast(node.clone()) {
            return Some(Self {
                sources: vec![text(each.iterable()?.syntax())],
                targets: pattern_names(each.pat()?.syntax()),
            });
        }
        if let Some(matched) = ast::MatchExpr::cast(node.clone()) {
            let targets = matched
                .match_arm_list()?
                .arms()
                .filter_map(|arm| arm.pat())
                .flat_map(|pattern| pattern_names(pattern.syntax()))
                .collect();
            return Some(Self {
                sources: vec![text(matched.expr()?.syntax())],
                targets,
            });
        }
        if let Some(condition) = ast::LetExpr::cast(node.clone()) {
            return Some(Self {
                sources: vec![text(condition.expr()?.syntax())],
                targets: pattern_names(condition.pat()?.syntax()),
            });
        }
        let (receiver, args): (Option<ast::Expr>, Vec<ast::Expr>) =
            if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
                (call.receiver(), call.arg_list()?.args().collect())
            } else {
                let call = ast::CallExpr::cast(node)?;
                (None, call.arg_list()?.args().collect())
            };
        let mut sources: Vec<String> = args.iter().map(|arg| text(arg.syntax())).collect();
        let mut targets = Vec::new();
        if let Some(receiver) = &receiver {
            targets.extend(root_local(receiver));
        }
        let mut takes_closure = false;
        for arg in &args {
            match arg {
                ast::Expr::RefExpr(reference) if reference.mut_token().is_some() => {
                    targets.extend(reference.expr().as_ref().and_then(root_local));
                }
                ast::Expr::ClosureExpr(closure) => {
                    takes_closure = true;
                    if let Some(params) = closure.param_list() {
                        targets.extend(pattern_names(params.syntax()));
                    }
                }
                _ => {}
            }
        }
        // A closure parameter takes what the receiver yields.
        if takes_closure && let Some(receiver) = &receiver {
            sources.push(text(receiver.syntax()));
        }
        Some(Self { sources, targets })
    }
}

fn is_loop(node: &SyntaxNode) -> bool {
    ast::ForExpr::can_cast(node.kind())
        || ast::WhileExpr::can_cast(node.kind())
        || ast::LoopExpr::can_cast(node.kind())
}

/// The names an `IdentPat` inside `pattern` binds.
fn pattern_names(pattern: &SyntaxNode) -> Vec<String> {
    pattern
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter_map(|pattern| pattern.name())
        .map(|name| name.text().trim_start_matches("r#").to_string())
        .collect()
}

/// The local a place expression starts from: `r` for `r`, `r.pre`,
/// `r.items[0]`, `*r` or `r.inner().log`.
fn root_local(expr: &ast::Expr) -> Option<String> {
    let mut expr = expr.clone();
    loop {
        expr = match expr {
            ast::Expr::FieldExpr(field) => field.expr()?,
            ast::Expr::IndexExpr(index) => index.base()?,
            ast::Expr::MethodCallExpr(call) => call.receiver()?,
            ast::Expr::ParenExpr(paren) => paren.expr()?,
            ast::Expr::PrefixExpr(prefix) => prefix.expr()?,
            ast::Expr::RefExpr(reference) => reference.expr()?,
            ast::Expr::PathExpr(path) => {
                let path = path.path().filter(|path| path.qualifier().is_none())?;
                let name = path.segment()?.name_ref()?;
                return Some(name.text().trim_start_matches("r#").to_string());
            }
            _ => return None,
        };
    }
}

/// A Rust identifier character, combining marks included (`a\u{301}r` is one
/// name), so a decomposed receiver is not split before its mark.
fn is_ident(ch: char) -> bool {
    ch == '_' || unicode_ident::is_xid_continue(ch)
}

/// Whether masked `text` reads a local in `holders` as a value: a whole word
/// that is not a field or method after `.`, not a call, and not a path
/// segment. A raw identifier's `r#` is split off by the separator, so its
/// bare name is read; the stray `r` can only add a connection.
fn names_holder(text: &str, holders: &BTreeSet<String>) -> bool {
    if holders.is_empty() {
        return false;
    }
    let mut start = None;
    for (at, ch) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        match (start, is_ident(ch)) {
            (None, true) => start = Some(at),
            (Some(from), false) => {
                start = None;
                let before = text[..from].trim_end();
                let after = text[at..].trim_start();
                // `..p` (a struct update base or a range end) reads `p`;
                // a single `.` before the name is a field or method.
                let read_as_value = (!before.ends_with('.') || before.ends_with(".."))
                    && !before.ends_with("::")
                    && !after.starts_with('(')
                    && !after.starts_with("::");
                if read_as_value && holders.contains(&text[from..at]) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether masked `text` holds a call of the owner: `.owner(`, a bare
/// `owner(`, or `Q::owner(` where `Q` is the owner's type, `Self`, or a
/// lowercase module segment; each also with a `::<..>` turbofish.
fn spells_owner_call(text: &str, owner: OwnerName<'_>) -> bool {
    text.match_indices(owner.name).any(|(start, _)| {
        let before = &text[..start];
        if before.chars().next_back().is_some_and(is_ident) {
            return false;
        }
        let after = &text[start + owner.name.len()..];
        if after.starts_with(is_ident) {
            return false;
        }
        let after = after.trim_start();
        if !(after.starts_with('(') || after.starts_with("::<")) {
            return false;
        }
        let Some(qualified) = before.trim_end().strip_suffix("::") else {
            return true;
        };
        let qualifier = qualified
            .trim_end()
            .rsplit(|ch: char| !is_ident(ch))
            .next()
            .unwrap_or_default();
        qualifier == "Self"
            || owner.impl_type == Some(qualifier)
            || qualifier
                .chars()
                .next()
                .is_some_and(|ch| ch.is_lowercase() || ch == '_')
    })
}

/// Whether the test body holds only its extracted assertions plus provably
/// inert discarded values, with no other path that can fail or observe the
/// owner's result.
///
/// Every statement must be either one of `test.assertions` (the caller has
/// already admitted each assertion) or a statement whose value is discarded
/// and whose expression cannot run user code: `let _ = <literal, tuple/array/
/// paren over literals, or direct owner call with literal-only arguments>;`
/// or the same expression as an expression statement. Paths and prefix
/// operators are not inert (a user-defined `Drop`, `Not` or `Neg` can run code
/// that calls the owner). Any other statement - an `if`, `panic!`,
/// `.unwrap()`/`.expect()`, helper call or assertion macro not in the
/// extracted set, binding local, path, prefix or operator expression, field,
/// index, method call, block, closure, macro, nested item, tail expression -
/// refuses, as does a body the parser cannot read cleanly. A zero-assertion
/// test with only discarded calls such as `let _ = gate(10);` is inert and may
/// agree vacuously.
pub(in crate::analysis) fn body_is_admitted_assertions_or_discards(
    test: &TestSummary,
    owner_name: &str,
) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(test.body.as_str()) else {
        return false;
    };
    let Some(function) = parse.tree().syntax().children().find_map(ast::Fn::cast) else {
        return false;
    };
    let Some(block) = function.body() else {
        return false;
    };
    if block.tail_expr().is_some() {
        return false;
    }
    let Some(statements) = block.stmt_list() else {
        return false;
    };
    let mut assertions: Vec<String> = test
        .assertions
        .iter()
        .map(|assertion| compact_statement(&assertion.text))
        .collect();
    for statement in statements.statements() {
        let compact = compact_statement(&statement.syntax().text().to_string());
        if let Some(index) = assertions
            .iter()
            .position(|assertion| *assertion == compact)
        {
            assertions.remove(index);
            continue;
        }
        if !statement_is_inert_discard(&statement, owner_name) {
            return false;
        }
    }
    assertions.is_empty()
}

/// Match statement text to extracted assertion text while ignoring layout
/// whitespace. Whitespace inside string literals is collapsed too; that can
/// only correlate an assertion statement with an extracted assertion fact
/// (all of which the caller already admitted), and an unmatched statement or
/// assertion still refuses, so it cannot admit a non-assertion statement.
fn compact_statement(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

fn statement_is_inert_discard(statement: &ast::Stmt, owner_name: &str) -> bool {
    match statement {
        ast::Stmt::LetStmt(binding) => {
            binding.let_else().is_none()
                && matches!(binding.pat(), Some(ast::Pat::WildcardPat(_)))
                && binding.initializer().is_some_and(|initializer| {
                    discard_expression_is_inert(&initializer, owner_name)
                })
        }
        ast::Stmt::ExprStmt(statement) => {
            statement.semicolon_token().is_some()
                && statement
                    .expr()
                    .is_some_and(|expression| discard_expression_is_inert(&expression, owner_name))
        }
        _ => false,
    }
}

/// The only call admitted as a discarded value is a direct call to the owner
/// under analysis with literal-only arguments; every other call can run
/// arbitrary test-helper code and refuses.
fn discard_expression_is_inert(expression: &ast::Expr, owner_name: &str) -> bool {
    match expression {
        ast::Expr::CallExpr(call) => {
            call_direct_name(call).as_deref() == Some(owner_name)
                && call.arg_list().is_some_and(|arguments| {
                    arguments
                        .args()
                        .all(|argument| inert_value_expression(&argument))
                })
        }
        _ => inert_value_expression(expression),
    }
}

/// Literal values and tuples/arrays/parentheses over them, with no path,
/// prefix operator or other expression that can run user code: dropping a
/// value with a user-defined `Drop`, or applying a user-defined `Not`/`Neg`,
/// can call the owner at a separating input and fail a test.
fn inert_value_expression(expression: &ast::Expr) -> bool {
    match expression {
        ast::Expr::Literal(_) => true,
        ast::Expr::ParenExpr(paren) => paren
            .expr()
            .is_some_and(|inner| inert_value_expression(&inner)),
        ast::Expr::ArrayExpr(array) => {
            array.semicolon_token().is_none()
                && array
                    .exprs()
                    .all(|element| inert_value_expression(&element))
        }
        ast::Expr::TupleExpr(tuple) => tuple.fields().all(|field| inert_value_expression(&field)),
        _ => false,
    }
}

fn call_direct_name(call: &ast::CallExpr) -> Option<String> {
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let segment = callee.path()?.segments().last()?;
    segment
        .name_ref()
        .map(|name| name.text().trim_start_matches("r#").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn statement_is_inert(source: &str, owner: &str) -> bool {
        let parse = parse_clean_source_file_memoized(source).expect("snippet parses");
        let function = parse
            .tree()
            .syntax()
            .children()
            .find_map(ast::Fn::cast)
            .expect("function");
        let body = function.body().expect("body");
        let statement = body
            .stmt_list()
            .expect("statements")
            .statements()
            .next()
            .expect("statement");
        statement_is_inert_discard(&statement, owner)
    }

    #[test]
    fn inert_discards_accept_only_literal_values_and_direct_owner_calls() {
        for source in [
            "fn t() { let _ = 5; }",
            "fn t() { let _ = true; }",
            "fn t() { let _ = 'x'; }",
            "fn t() { let _ = \"text\"; }",
            "fn t() { let _ = (); }",
            "fn t() { let _ = []; }",
            "fn t() { let _ = (1, 2); }",
            "fn t() { let _ = [1, 2, 3]; }",
            "fn t() { let _ = (1, (2, [3, 4])); }",
            "fn t() { let _ = ((5)); }",
            "fn t() { let _ = thr(10); }",
            "fn t() { let _ = thr(10, [1, 2], (3, 4)); }",
            "fn t() { thr(10); }",
        ] {
            assert!(statement_is_inert(source, "thr"), "{source}");
        }
        for source in [
            "fn t() { let _ = Boom; }",
            "fn t() { let _ = !Probe; }",
            "fn t() { let _ = -1; }",
            "fn t() { let _ = !true; }",
            "fn t() { let _ = (1, Boom); }",
            "fn t() { let _ = [1, Boom]; }",
            "fn t() { let _ = (Boom); }",
            "fn t() { let _ = thr(Boom); }",
            "fn t() { let _ = other(10); }",
            "fn t() { let _ = thr(10).to_string(); }",
            "fn t() { let _ = { 1 }; }",
            "fn t() { let _ = vec![1]; }",
            "fn t() { let _ = [1; 2]; }",
            "fn t() { Boom; }",
        ] {
            assert!(!statement_is_inert(source, "thr"), "{source}");
        }
    }
}

//! #21775: the owner call an exact assertion compares, read through the
//! plain locals of a straight-line test:
//!
//! ```text
//! let kind = Kind::A;
//! let got = rate(kind);
//! assert_eq!(got, 2);
//! ```
//!
//! reads as `assert_eq!(rate(Kind::A), 2)`. Only the test function's own
//! top-level statements take part. A name reads as its initializer when the
//! test binds it exactly once, by a plain immutable `let` before the
//! assertion. The expected side must not come from the owner, also not through
//! another function or a constant, and nothing may leave the test before the
//! assertion. Everything else reads as no call.

use super::*;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode,
    ast::{self, HasArgList, HasAttrs, HasName},
};

/// One top-level exact assertion of a test, with the owner call it compares.
#[derive(Clone, Debug)]
pub(in crate::analysis::classify) struct ComparedCall {
    line: usize,
    /// The assertion's source without its whitespace.
    assertion: String,
    /// The owner call, each local in its input replaced by its value.
    pub(in crate::analysis::classify) call: String,
    /// What the compared value is made of besides the test's locals. Any of
    /// these may run the owner.
    pub(in crate::analysis::classify) expected_names: ExpectedNames,
}

/// A function, constant or parameter that an expected value names, after the
/// type it is named on (`Money` in `Money::new(8)`).
pub(in crate::analysis) type ExpectedNames = BTreeSet<(Option<String>, String)>;

/// The test (file, first line, name), the owner's name, and whether the
/// owner's receiver is the input that is read.
pub(super) type ComparedCallsKey = (PathBuf, usize, String, String, bool);

/// Macros that evaluate or format their operands and bind no name.
const READING_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "dbg",
    "eprintln",
    "format",
    "print",
    "println",
    "vec",
];

/// The reading macros whose value is or holds the operand itself.
const HANDING_BACK_MACROS: &[&str] = &["dbg", "vec"];

/// Stands for a local whose value is not read. No variant is spelled so.
const UNREAD_LOCAL: &str = "unread_local";

/// Methods of the std types that change nothing.
const READING_METHODS: &[&str] = &["is_empty", "is_err", "is_none", "is_ok", "is_some", "len"];

impl OwnerPinSyntax {
    /// The owner call that `assertion` compares with a value of its own.
    pub(in crate::analysis::classify) fn compared_owner_call(
        &self,
        test: &TestSummary,
        assertion: &OracleFact,
        owner: &str,
        receiver_is_input: bool,
    ) -> Option<ComparedCall> {
        let key = (
            test.file.clone(),
            test.start_line,
            test.name.clone(),
            owner.to_string(),
            receiver_is_input,
        );
        let calls = self.compared_calls.get_or_build(&key, || {
            compared_calls(test, owner, receiver_is_input).unwrap_or_default()
        });
        let text = without_whitespace(assertion.text.trim_end().trim_end_matches(';'));
        calls
            .iter()
            .find(|held| held.line == assertion.line && held.assertion == text)
            .cloned()
    }

    /// Adds to `names` what the constants among them are made of. `None`
    /// when one of them names `owner`.
    pub(in crate::analysis::classify) fn with_constant_names(
        &self,
        mut names: ExpectedNames,
        test: &TestSummary,
        owner: &str,
        owner_file: &Path,
        index: &RustIndex,
    ) -> Option<ExpectedNames> {
        let constants = index
            .call_identity_memos
            .workspace_constants(|| workspace_constant_table(index));
        let in_scope = constant_scope(index, test, owner_file);
        let mut seen = BTreeSet::new();
        let mut pending: Vec<String> = names.iter().map(|(_, name)| name.clone()).collect();
        while let Some(name) = pending.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            let initializers = constants.get(&name).into_iter().flatten();
            for (_, initializer, _) in initializers.filter(|(file, _, _)| in_scope(file)) {
                if mentions(initializer, owner) {
                    return None;
                }
                let inside = names_in(initializer);
                pending.extend(inside.iter().map(|(_, name)| name.clone()));
                names.extend(inside);
            }
        }
        Some(names)
    }
}

fn without_whitespace(text: &str) -> String {
    text.split_whitespace().collect()
}

/// Every top-level exact assertion of `test` that compares one call of
/// `owner`. `None` when the test's body leaves a name or an exit unread.
fn compared_calls(
    test: &TestSummary,
    owner: &str,
    receiver_is_input: bool,
) -> Option<Vec<ComparedCall>> {
    if test.attrs.iter().any(|attr| attr.contains("should_panic"))
        || !every_mention_is_a_call(&test.body, owner)
    {
        return None;
    }
    let parse = crate::analysis::syntax::parse_clean_source_file(&test.body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let block = function.body()?;
    if block.syntax().descendants().any(|node| {
        ast::Item::can_cast(node.kind())
            && node.kind() != SyntaxKind::MACRO_CALL
            && mentions(&node.text().to_string(), owner)
    }) {
        return None;
    }
    let locals = Locals::of(&function, owner, receiver_is_input)?;
    let mut calls = Vec::new();
    for assertion in top_level_macros(&block) {
        let name = assertion.path()?.syntax().text().to_string();
        let text = assertion.syntax().text().to_string();
        let sides = match name.as_str() {
            "assert_eq" => {
                assertion_comparison_operands(&text).map(|sides| sides.map(str::to_string))
            }
            "assert" => equality_condition_operands(&text),
            _ => None,
        };
        let Some([left, right]) = sides else {
            continue;
        };
        let start = usize::from(assertion.syntax().text_range().start());
        if locals.first_exit.is_some_and(|exit| exit < start) {
            break;
        }
        let (compared, expected) = match (locals.stays(&right), locals.stays(&left)) {
            (true, false) => (&left, &right),
            (false, true) => (&right, &left),
            _ => continue,
        };
        let call = locals.owner_call(compared, start);
        let line = test.start_line + test.body.get(..start)?.matches('\n').count();
        if let Some((call, expected_names)) = call.zip(names_behind(expected, &block)) {
            calls.push(ComparedCall {
                line,
                assertion: without_whitespace(&text),
                call,
                expected_names,
            });
        }
    }
    Some(calls)
}

/// The macro calls that are whole statements of `block`, with no attribute.
fn top_level_macros(block: &ast::BlockExpr) -> impl Iterator<Item = ast::MacroCall> {
    let list = block.stmt_list();
    let tail = list.as_ref().and_then(ast::StmtList::tail_expr);
    list.into_iter()
        .flat_map(|list| list.statements())
        .filter_map(|statement| match statement {
            ast::Stmt::ExprStmt(statement) => statement.expr(),
            _ => None,
        })
        .chain(tail)
        .filter_map(|expression| match expression {
            // `#[cfg(any())] assert_eq!(..);` holds its attribute outside the call.
            ast::Expr::MacroExpr(expression)
                if !expression
                    .syntax()
                    .children()
                    .any(|child| ast::Attr::can_cast(child.kind())) =>
            {
                expression.macro_call()
            }
            _ => None,
        })
        .filter(|call| call.attrs().next().is_none())
}

struct Locals<'a> {
    owner: &'a str,
    receiver_is_input: bool,
    /// Plain locals: where the `let` ends, and the value written out.
    values: BTreeMap<String, (usize, String)>,
    /// Plain locals that hold an owner call's result.
    results: BTreeMap<String, (usize, String)>,
    /// Names whose value may come from the owner or may change.
    moving: BTreeSet<String>,
    /// Every name a pattern of the test binds, or a macro may bind.
    bound: BTreeSet<String>,
    /// Where the first `return` or process exit stands.
    first_exit: Option<usize>,
}

impl<'a> Locals<'a> {
    fn of(function: &ast::Fn, owner: &'a str, receiver_is_input: bool) -> Option<Self> {
        let block = function.body()?;
        let list = block.stmt_list()?;
        let mut locals = Locals {
            owner,
            receiver_is_input,
            values: BTreeMap::new(),
            results: BTreeMap::new(),
            moving: BTreeSet::new(),
            bound: BTreeSet::new(),
            first_exit: first_exit(block.syntax()),
        };
        let introduced = introduced_names(function.syntax(), &mut locals.bound);
        for statement in block.syntax().descendants() {
            let (pattern, initializer) = if let Some(held) = ast::LetStmt::cast(statement.clone()) {
                (held.pat(), held.initializer())
            } else if let Some(held) = ast::LetExpr::cast(statement.clone()) {
                (held.pat(), held.expr())
            } else {
                continue;
            };
            let Some(pattern) = pattern else {
                continue;
            };
            let from_owner = initializer
                .as_ref()
                .is_some_and(|value| !locals.stays(&value.syntax().text().to_string()));
            for bound in pattern
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast)
            {
                if (from_owner || initializer.is_none() || bound.mut_token().is_some())
                    && let Some(name) = bound.name()
                {
                    locals.moving.insert(name.text().to_string());
                }
            }
            let Some(held) = ast::LetStmt::cast(statement) else {
                continue;
            };
            if held.syntax().parent().as_ref() != Some(list.syntax())
                || held.let_else().is_some()
                || held.attrs().next().is_some()
            {
                continue;
            }
            let Some((name, value)) = plain_name(&pattern).zip(initializer) else {
                continue;
            };
            if introduced.get(&name) != Some(&1) {
                continue;
            }
            let end = usize::from(held.syntax().text_range().end());
            if let Some(call) = locals.written_out_call(&value, end) {
                if !may_change(block.syntax(), &name) {
                    locals.results.insert(name, (end, call));
                }
            } else if !from_owner && is_plain_value(&value) {
                let text = locals.written_out(&value, end);
                locals.values.insert(name, (end, text));
            }
        }
        Some(locals)
    }

    /// Whether `text` names neither the owner nor a value it may move.
    fn stays(&self, text: &str) -> bool {
        !mentions(text, self.owner) && !self.moving.iter().any(|name| mentions(text, name))
    }

    /// The owner call that `operand` is, or that the local it names holds.
    fn owner_call(&self, operand: &str, before: usize) -> Option<String> {
        let operand = operand.trim();
        if let Some((end, call)) = self.results.get(operand) {
            return (*end <= before).then(|| call.clone());
        }
        let expression = crate::analysis::syntax::parse_clean_expression(operand)?;
        self.written_out_call(&expression, before)
    }

    fn written_out_call(&self, value: &ast::Expr, before: usize) -> Option<String> {
        let is_owner = match value {
            ast::Expr::CallExpr(call) => match call.expr()? {
                ast::Expr::PathExpr(callee) => {
                    callee.path()?.segment()?.name_ref()?.text() == self.owner
                }
                _ => false,
            },
            ast::Expr::MethodCallExpr(call) => call.name_ref()?.text() == self.owner,
            _ => false,
        };
        is_owner.then(|| self.written_out(value, before))
    }

    /// The source of `value`, each plain local that stands as a whole
    /// argument, element or borrowed operand replaced by its own value.
    /// Any other local loses its name, which may be spelled like a variant
    /// (`let mut Alpha = Kind::Beta;`).
    fn written_out(&self, value: &ast::Expr, before: usize) -> String {
        let root = value.syntax();
        let from = root.text_range().start();
        let mut text = root.text().to_string();
        let mut named = Vec::new();
        for path in root.descendants().filter_map(ast::PathExpr::cast) {
            let name = path.syntax().text().to_string();
            if !self.bound.contains(&name) {
                continue;
            }
            let held = self
                .values
                .get(&name)
                .filter(|(end, _)| *end <= before)
                .filter(|_| path.syntax() == root || self.is_whole_value(&path))
                .map_or(UNREAD_LOCAL, |(_, held)| held.as_str());
            named.push((path.syntax().text_range() - from, held));
        }
        named.reverse();
        for (range, held) in named {
            text.replace_range(std::ops::Range::<usize>::from(range), held);
        }
        text
    }

    fn is_whole_value(&self, path: &ast::PathExpr) -> bool {
        path.syntax()
            .parent()
            .is_none_or(|parent| match parent.kind() {
                SyntaxKind::ARG_LIST | SyntaxKind::TUPLE_EXPR | SyntaxKind::REF_EXPR => true,
                SyntaxKind::METHOD_CALL_EXPR => {
                    self.receiver_is_input
                        && ast::MethodCallExpr::cast(parent)
                            .and_then(|call| call.name_ref())
                            .is_some_and(|name| name.text() == self.owner)
                }
                _ => false,
            })
    }
}

/// The name of a pattern that is only a name.
fn plain_name(pattern: &ast::Pat) -> Option<String> {
    let ast::Pat::IdentPat(pattern) = pattern else {
        return None;
    };
    if pattern.mut_token().is_some() || pattern.ref_token().is_some() || pattern.pat().is_some() {
        return None;
    }
    Some(pattern.name()?.text().to_string())
}

/// Whether `value` is written out: literals, paths, and calls, borrows and
/// tuples of them. Reading one twice gives the same value.
fn is_plain_value(value: &ast::Expr) -> bool {
    match value {
        ast::Expr::Literal(_) | ast::Expr::PathExpr(_) => true,
        ast::Expr::PrefixExpr(prefix) => {
            prefix.op_kind() == Some(ast::UnaryOp::Neg)
                && matches!(prefix.expr(), Some(ast::Expr::Literal(_)))
        }
        ast::Expr::RefExpr(borrow) => {
            borrow.mut_token().is_none() && borrow.expr().as_ref().is_some_and(is_plain_value)
        }
        ast::Expr::TupleExpr(tuple) => tuple.fields().all(|field| is_plain_value(&field)),
        ast::Expr::CallExpr(call) => {
            matches!(call.expr(), Some(ast::Expr::PathExpr(_)))
                && call
                    .arg_list()
                    .is_some_and(|list| list.args().all(|argument| is_plain_value(&argument)))
        }
        _ => false,
    }
}

/// How often the test introduces each name: patterns, items and imports, and
/// any name a macro that may bind it is handed. The names of patterns and
/// macros also go into `bound`.
fn introduced_names(root: &SyntaxNode, bound: &mut BTreeSet<String>) -> BTreeMap<String, usize> {
    let mut names = BTreeMap::new();
    let mut add = |name: String| *names.entry(name).or_insert(0) += 1;
    for node in root.descendants() {
        if let Some(name) = ast::Name::cast(node.clone()) {
            if node
                .parent()
                .is_some_and(|parent| ast::IdentPat::can_cast(parent.kind()))
            {
                bound.insert(name.text().to_string());
            }
            add(name.text().to_string());
        } else if let Some(import) = ast::UseTree::cast(node.clone()) {
            if import.rename().is_none()
                && let Some(name) = import.path().and_then(|path| path.segment()?.name_ref())
            {
                add(name.text().to_string());
            }
        } else if let Some(call) = ast::MacroCall::cast(node) {
            let reads = call
                .path()
                .is_some_and(|path| READING_MACROS.contains(&&*path.syntax().text().to_string()));
            if !reads && let Some(tokens) = call.token_tree() {
                tokens
                    .syntax()
                    .descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .filter(|token| token.kind() == SyntaxKind::IDENT)
                    .for_each(|token| {
                        bound.insert(token.text().to_string());
                        add(token.text().to_string());
                    });
            }
        }
    }
    names
}

/// Whether a use of `name` may change what it holds: `got.set(2)`, also
/// among a macro's operands. A use as a whole operand (`dbg!(got);`), or
/// under one of the [`READING_METHODS`], only reads it. `dbg!(&got).set(2)`
/// does not: the macro hands `got` on.
fn may_change(block: &SyntaxNode, name: &str) -> bool {
    let outside_macros = block
        .descendants()
        .filter_map(ast::NameRef::cast)
        .any(|used| used.text() == name);
    outside_macros
        || block
            .descendants()
            .filter_map(ast::MacroCall::cast)
            .filter_map(|call| Some((hands_operands_on(&call), call.token_tree()?)))
            .any(|(hands_on, operands)| {
                operands
                    .syntax()
                    .descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .filter(|token| token.kind() == SyntaxKind::IDENT && token.text() == name)
                    .any(|token| {
                        let mut after =
                            std::iter::successors(token.next_token(), |token| token.next_token())
                                .filter(|token| !token.kind().is_trivia());
                        if after.next().is_some_and(|dot| dot.text() == ".") {
                            return after
                                .next()
                                .is_none_or(|method| !READING_METHODS.contains(&method.text()));
                        }
                        hands_on || token.parent().as_ref() != Some(operands.syntax())
                    })
            })
}

/// Whether code around `call` gets one of its operands: `dbg!(&got).set(2)`,
/// `let held = vec![&got];`. A `dbg!(got);` of its own drops it.
fn hands_operands_on(call: &ast::MacroCall) -> bool {
    let hands_back = call
        .path()
        .is_some_and(|path| HANDING_BACK_MACROS.contains(&&*path.syntax().text().to_string()));
    hands_back
        && !call
            .syntax()
            .parent()
            .and_then(|expression| expression.parent())
            .is_some_and(|parent| ast::ExprStmt::can_cast(parent.kind()))
}

/// The start of the first thing that may leave the test early.
fn first_exit(block: &SyntaxNode) -> Option<usize> {
    block
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .find(|token| {
            token.kind() == SyntaxKind::RETURN_KW
                || token.kind() == SyntaxKind::IDENT && matches!(token.text(), "exit" | "abort")
        })
        .map(|token| usize::from(token.text_range().start()))
}

/// What `expected` names once each name that `block` introduces is read as
/// the statement that introduces it. `None` when a macro that may run
/// anything stands in it.
fn names_behind(expected: &str, block: &ast::BlockExpr) -> Option<ExpectedNames> {
    let introduced = block
        .syntax()
        .descendants()
        .filter(|node| {
            ast::LetStmt::can_cast(node.kind())
                || ast::Item::can_cast(node.kind()) && !ast::MacroCall::can_cast(node.kind())
        })
        .map(|statement| {
            let names = if let Some(held) = ast::LetStmt::cast(statement.clone()) {
                held.pat()
                    .iter()
                    .flat_map(|pattern| pattern.syntax().descendants())
                    .filter_map(ast::IdentPat::cast)
                    .filter_map(|bound| bound.name())
                    .map(|name| name.text().to_string())
                    .collect::<Vec<_>>()
            } else {
                statement
                    .children()
                    .filter_map(ast::Name::cast)
                    .map(|name| name.text().to_string())
                    .collect()
            };
            (names, statement.text().to_string())
        })
        .collect::<Vec<_>>();
    let mut read = BTreeSet::new();
    let mut found = ExpectedNames::new();
    let mut pending = vec![expected.to_string()];
    while let Some(text) = pending.pop() {
        if runs_an_unread_macro(&text) {
            return None;
        }
        // `let want = want();` calls the function, not the local.
        found.extend(super::super::reveal::called_paths(&text));
        for (ty, name) in names_in(&text) {
            let statements = introduced
                .iter()
                .enumerate()
                .filter(|(_, (names, _))| ty.is_none() && names.contains(&name))
                .collect::<Vec<_>>();
            if statements.is_empty() {
                found.insert((ty, name));
            }
            for (at, (_, statement)) in statements {
                if read.insert(at) {
                    pending.push(statement.clone());
                }
            }
        }
    }
    Some(found)
}

/// Every name that code in `text` calls, reads or captures in a format
/// string. A field (`w.total`) and a field's label are not names of a value.
fn names_in(text: &str) -> ExpectedNames {
    let mut names: ExpectedNames = super::super::reveal::called_paths(text)
        .into_iter()
        .collect();
    let masked = mask_comments_and_strings(text);
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mut at = 0;
    while let Some(start) = masked[at..].find(is_word).map(|found| at + found) {
        let end = masked[start..]
            .find(|ch| !is_word(ch))
            .map_or(masked.len(), |length| start + length);
        at = end;
        let (before, after) = (masked[..start].trim_end(), masked[end..].trim_start());
        let is_field = before.ends_with('.') && !before.ends_with("..");
        let is_label = after.starts_with(':') && !after.starts_with("::");
        let is_called = after.starts_with(['(', '!']) || after.starts_with("::");
        if is_plain_identifier(&masked[start..end]) && !is_field && !is_label && !is_called {
            names.insert((None, masked[start..end].to_string()));
        }
    }
    for (open, _) in text.match_indices('{') {
        let captured = &text[open + 1..];
        let length = captured.find(|ch| !is_word(ch)).unwrap_or(captured.len());
        if captured[length..].starts_with(['}', ':']) && is_plain_identifier(&captured[..length]) {
            names.insert((None, captured[..length].to_string()));
        }
    }
    names
}

/// Whether `text` calls a macro other than the ones that only read their
/// operands.
fn runs_an_unread_macro(text: &str) -> bool {
    let masked = mask_comments_and_strings(text);
    masked.match_indices('!').any(|(at, _)| {
        let name = masked[..at]
            .rsplit(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .next()
            .unwrap_or_default();
        is_plain_identifier(name)
            && masked[at + 1..].trim_start().starts_with(['(', '[', '{'])
            && !READING_MACROS.contains(&name)
    })
}

/// Whether code in `text` names `name`, also as an inline format capture.
fn mentions(text: &str, name: &str) -> bool {
    contains_as_whole_word(&mask_comments_and_strings(text), name)
        || text.match_indices(name).any(|(at, _)| {
            text[..at].ends_with('{') && text[at + name.len()..].starts_with(['}', ':'])
        })
}

/// Whether the body names the owner only as the callee of a call. Any other
/// mention may bind the name to something else.
fn every_mention_is_a_call(body: &str, owner: &str) -> bool {
    let masked = mask_comments_and_strings(body);
    let mentions = whole_word_offsets(&masked, owner);
    !mentions.is_empty()
        && mentions
            .iter()
            .all(|offset| masked[offset + owner.len()..].trim_start().starts_with('('))
}

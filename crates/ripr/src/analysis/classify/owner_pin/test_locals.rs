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
//! assertion. The expected side must not come from the owner, and nothing may
//! leave the test before the assertion. Everything else reads as no call.

use super::*;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode,
    ast::{self, HasArgList, HasAttrs, HasName},
};

/// One top-level exact assertion of a test, with the owner call it compares.
#[derive(Clone, Debug)]
pub(super) struct ComparedCall {
    line: usize,
    /// The assertion's source without its whitespace.
    assertion: String,
    /// The owner call, each local in its input replaced by its value.
    call: String,
}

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

impl OwnerPinSyntax {
    /// The owner call that `assertion` compares with a value of its own.
    pub(in crate::analysis) fn compared_owner_call(
        &self,
        test: &TestSummary,
        assertion: &OracleFact,
        owner: &str,
        receiver_is_input: bool,
    ) -> Option<String> {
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
            .map(|held| held.call.clone())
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
        let call = match (locals.stays(&right), locals.stays(&left)) {
            (true, false) => locals.owner_call(&left, start),
            (false, true) => locals.owner_call(&right, start),
            _ => None,
        };
        let line = test.start_line + test.body.get(..start)?.matches('\n').count();
        if let Some(call) = call {
            calls.push(ComparedCall {
                line,
                assertion: without_whitespace(&text),
                call,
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
            ast::Expr::MacroExpr(expression) => expression.macro_call(),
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
            first_exit: first_exit(block.syntax()),
        };
        let introduced = introduced_names(function.syntax());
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
                if !is_used_outside_macros(block.syntax(), &name) {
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
    fn written_out(&self, value: &ast::Expr, before: usize) -> String {
        let root = value.syntax();
        let from = root.text_range().start();
        let mut text = root.text().to_string();
        let mut named = root
            .descendants()
            .filter_map(ast::PathExpr::cast)
            .filter(|path| self.is_whole_value(path))
            .filter_map(|path| {
                let name = path.syntax().text().to_string();
                let (end, held) = self.values.get(&name)?;
                (*end <= before).then(|| (path.syntax().text_range() - from, held.clone()))
            })
            .collect::<Vec<_>>();
        named.reverse();
        for (range, held) in named {
            text.replace_range(std::ops::Range::<usize>::from(range), &held);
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
/// any name a macro that may bind it is handed.
fn introduced_names(root: &SyntaxNode) -> BTreeMap<String, usize> {
    let mut names = BTreeMap::new();
    let mut add = |name: String| *names.entry(name).or_insert(0) += 1;
    for node in root.descendants() {
        if let Some(name) = ast::Name::cast(node.clone()) {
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
                    .for_each(|token| add(token.text().to_string()));
            }
        }
    }
    names
}

/// A use of `name` that is not an operand of a macro (`got.set(2)`) may
/// change what it holds.
fn is_used_outside_macros(block: &SyntaxNode, name: &str) -> bool {
    block
        .descendants()
        .filter_map(ast::NameRef::cast)
        .any(|used| used.text() == name)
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

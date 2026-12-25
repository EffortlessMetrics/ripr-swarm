//! A local that only stands for a function (`let f = Type::func;`).
//!
//! Table tests often bind the function under test to a short name and call it
//! once per row. Each `f(..)` is then a call of that function, so the test is
//! read as if it had written `Type::func(..)`. The binding goes away with it:
//! what is left passes no function around as a value.
//!
//! The local must stand for nothing else. It is bound once, by a plain `let`
//! in the outermost block of the test, to a path; no other name in the test
//! can take its place or the path's; and every later mention is a call that
//! ripr can see is one. Otherwise the test keeps its own text.
//!
//! The path is seldom as long as the local, so whatever follows the test moves
//! in the text. Seam ids and `agent stub` go by the byte place of production
//! functions, so a test with one of those after it keeps its own text too.

use super::owner_pin::unraw;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxToken, TextRange, TextSize,
    ast::{self, HasAttrs, HasName, HasVisibility},
};

/// Macros whose arguments are ordinary expressions, so `f(..)` in one is a
/// call.
const EXPRESSION_MACROS: [&str; 16] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "dbg",
    "eprintln",
    "format",
    "matches",
    "panic",
    "print",
    "println",
    "vec",
    "write",
    "writeln",
];

/// Whether some `let` of the text binds nothing but a path, so that most files
/// are not parsed a second time.
pub(super) fn may_bind_a_function(text: &str) -> bool {
    text.match_indices("let ").any(|(at, _)| {
        text[at..]
            .split(';')
            .next()
            .and_then(|statement| statement.split_once('='))
            .is_some_and(|(_, value)| {
                let value = value.trim();
                !value.is_empty()
                    && value.chars().all(|character| {
                        character.is_alphanumeric() || matches!(character, '_' | ':' | '#')
                    })
            })
    })
}

/// `text` with every such local of the functions `is_test` accepts replaced
/// by its path, or `None` when there is none. Lines keep their numbers.
pub(super) fn with_function_locals_named(
    source: &ast::SourceFile,
    text: &str,
    is_test: impl Fn(&ast::Fn) -> bool,
    in_test_module: impl Fn(&ast::Fn) -> bool,
) -> Option<String> {
    let functions: Vec<ast::Fn> = source
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .collect();
    let production = ProductionStarts::read(&functions, &is_test, &in_test_module);
    let mut edits: Vec<(TextRange, String)> = functions
        .iter()
        .filter(|function| is_test(function))
        .filter(|test| !production.any_after(test, in_test_module(test)))
        .flat_map(edits_for)
        .collect();
    if edits.is_empty() {
        return None;
    }
    edits.sort_by_key(|(range, _)| range.start());
    let mut named = String::with_capacity(text.len());
    let mut copied = 0;
    for (range, replacement) in edits {
        named.push_str(text.get(copied..usize::from(range.start()))?);
        named.push_str(&replacement);
        copied = usize::from(range.end());
    }
    named.push_str(text.get(copied..)?);
    Some(named)
}

/// Where the last functions outside the test code of a file start.
struct ProductionStarts {
    last: Option<TextSize>,
    last_visible: Option<TextSize>,
}

impl ProductionStarts {
    fn read(
        functions: &[ast::Fn],
        is_test: impl Fn(&ast::Fn) -> bool,
        in_test_module: impl Fn(&ast::Fn) -> bool,
    ) -> Self {
        let start = |function: &ast::Fn| function.syntax().text_range().start();
        let outside: Vec<&ast::Fn> = functions
            .iter()
            .filter(|function| !is_test(function) && !in_test_module(function))
            .collect();
        Self {
            last: outside.iter().map(|function| start(function)).max(),
            last_visible: outside
                .iter()
                .filter(|function| function.visibility().is_some())
                .map(|function| start(function))
                .max(),
        }
    }

    /// Whether production code follows `test`. A test outside any test module
    /// sits in a test file as a rule, where a private function is a helper,
    /// so only a function with a visibility counts there.
    fn any_after(&self, test: &ast::Fn, in_test_module: bool) -> bool {
        let last = if in_test_module {
            self.last
        } else {
            self.last_visible
        };
        last.is_some_and(|start| start >= test.syntax().text_range().end())
    }
}

/// The edits that name each function local of one test.
fn edits_for(function: &ast::Fn) -> Vec<(TextRange, String)> {
    let Some(statements) = function.body().and_then(|body| body.stmt_list()) else {
        return Vec::new();
    };
    let locals: Vec<(ast::LetStmt, String, String)> = statements
        .statements()
        .filter_map(|statement| match statement {
            ast::Stmt::LetStmt(binding) => Some(binding),
            _ => None,
        })
        .filter_map(|binding| {
            let (name, path) = function_local(&binding)?;
            Some((binding, name, path))
        })
        .collect();
    if locals.is_empty() || holds_items_or_globs(statements.syntax()) {
        return Vec::new();
    }
    locals
        .iter()
        .filter_map(|(binding, name, path)| edits_for_local(function, binding, name, path))
        .flatten()
        .collect()
}

/// Whether the test declares an item, which does not see its locals, or
/// imports by glob, which may bind any name.
fn holds_items_or_globs(statements: &ra_ap_syntax::SyntaxNode) -> bool {
    statements.descendants().any(|node| {
        ast::UseTree::cast(node.clone()).is_some_and(|tree| tree.star_token().is_some())
            || ast::Item::cast(node)
                .is_some_and(|item| !matches!(item, ast::Item::Use(_) | ast::Item::MacroCall(_)))
    })
}

/// The name and the path of `let name = path::to::function;`.
fn function_local(binding: &ast::LetStmt) -> Option<(String, String)> {
    if binding.ty().is_some() || binding.let_else().is_some() || binding.attrs().next().is_some() {
        return None;
    }
    let ast::Pat::IdentPat(pattern) = binding.pat()? else {
        return None;
    };
    if pattern.mut_token().is_some() || pattern.ref_token().is_some() || pattern.pat().is_some() {
        return None;
    }
    let ast::Expr::PathExpr(value) = binding.initializer()? else {
        return None;
    };
    let path = value.path()?;
    let function = path.segment()?.name_ref()?.text().to_string();
    // A constant or a variant is no function, and generic arguments would
    // have to move to each call.
    let plain = path
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .all(|token| {
            matches!(
                token.kind(),
                SyntaxKind::IDENT
                    | SyntaxKind::COLON2
                    | SyntaxKind::SELF_KW
                    | SyntaxKind::SELF_TYPE_KW
                    | SyntaxKind::SUPER_KW
                    | SyntaxKind::CRATE_KW
            )
        });
    (plain && unraw(&function).starts_with(|first: char| first.is_lowercase() || first == '_'))
        .then_some(())?;
    Some((
        pattern.name()?.text().to_string(),
        path.syntax().text().to_string(),
    ))
}

fn edits_for_local(
    function: &ast::Fn,
    binding: &ast::LetStmt,
    name: &str,
    path: &str,
) -> Option<Vec<(TextRange, String)>> {
    let statement = binding.syntax().text_range();
    let first = path.split("::").next()?;
    let binds = |wanted: &str| {
        function
            .syntax()
            .descendants()
            .filter_map(ast::Name::cast)
            .filter(|declared| unraw(declared.text()) == unraw(wanted))
            .count()
    };
    let imported = function
        .syntax()
        .descendants()
        .filter_map(ast::Use::cast)
        .flat_map(|item| item.syntax().descendants_with_tokens())
        .filter_map(|element| element.into_token())
        .any(|token| unraw(token.text()) == unraw(first));
    if name == "_" || binds(name) != 1 || binds(first) != 0 || imported {
        return None;
    }
    let mut edits = Vec::new();
    for token in function
        .body()?
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT && unraw(token.text()) == unraw(name))
    {
        if statement.contains_range(token.text_range()) {
            continue;
        }
        if token.text_range().start() < statement.end() || !is_visible_call(&token) {
            return None;
        }
        edits.push((token.text_range(), path.to_string()));
    }
    if edits.is_empty() {
        return None;
    }
    // Only line breaks stay of the binding.
    let lines = binding.syntax().text().to_string().matches('\n').count();
    edits.push((statement, "\n".repeat(lines)));
    Some(edits)
}

/// Whether the token is the callee of a call: `f(..)` in code, or in the
/// arguments of a macro that only takes expressions.
fn is_visible_call(token: &SyntaxToken) -> bool {
    let trivia = |token: &SyntaxToken| token.kind().is_trivia();
    let next = std::iter::successors(token.next_token(), SyntaxToken::next_token)
        .find(|token| !trivia(token));
    let previous = std::iter::successors(token.prev_token(), SyntaxToken::prev_token)
        .find(|token| !trivia(token));
    next.is_some_and(|token| token.kind() == SyntaxKind::L_PAREN)
        && !previous.is_some_and(|token| {
            matches!(
                token.kind(),
                SyntaxKind::DOT
                    | SyntaxKind::COLON2
                    | SyntaxKind::COLON
                    | SyntaxKind::FN_KW
                    | SyntaxKind::DOLLAR
                    | SyntaxKind::POUND
            )
        })
        && token
            .parent_ancestors()
            .filter_map(ast::MacroCall::cast)
            .all(|call| {
                call.path()
                    .and_then(|path| path.as_single_name_ref())
                    .is_some_and(|name| EXPRESSION_MACROS.contains(&name.text()))
            })
        && !in_nested_macro(token)
}

/// Whether a macro call inside the macro's own tokens holds the token. Those
/// tokens are not parsed, so `name!(.. f(..) ..)` is found by its `!`.
fn in_nested_macro(token: &SyntaxToken) -> bool {
    token
        .parent_ancestors()
        .filter_map(ast::TokenTree::cast)
        .any(|tree| {
            let before = tree
                .syntax()
                .first_token()
                .and_then(|open| open.prev_token());
            let Some(bang) = before.filter(|token| token.kind() == SyntaxKind::BANG) else {
                return false;
            };
            // A `!` before a group may also be a negation: `!(f(1))`.
            bang.prev_token()
                .is_some_and(|name| name.kind() == SyntaxKind::IDENT)
                && !bang
                    .prev_token()
                    .is_some_and(|name| EXPRESSION_MACROS.contains(&name.text()))
        })
}

#[cfg(test)]
mod tests;

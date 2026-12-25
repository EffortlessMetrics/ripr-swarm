//! #21212: a changed `let` whose every later read sits on a changed line
//! that carries its own classified probe.
//!
//! A new local binding is not a behavior of its own: its value matters only
//! where it is read. When every read of every name the statement binds is on
//! a changed line that already has a classified finding, the binding's
//! generic `static_unknown` probe ("ripr cannot tell") repeats nothing those
//! findings do not already cover and only leads the first screen with an
//! analyzer limit. A read on an unchanged or unclassified line, a pattern
//! other than plain or tuple names, a block-shaped initializer, a binding
//! with no later read, or an owner that does not parse cleanly keeps the
//! probe. A read on the line of another such binding counts as covered: that
//! binding's own reads are the classified ones.

use crate::analysis::rust_index::FunctionSummary;
use ra_ap_syntax::{AstNode, SyntaxKind, ast, ast::HasName};
use std::collections::BTreeSet;

/// Whether the `static_unknown` probe on `line` belongs to a `let` statement
/// of `owner` all of whose bound names are read only on `classified` lines.
pub(super) fn binding_read_only_on_classified_lines(
    owner: &FunctionSummary,
    line: usize,
    classified: &BTreeSet<usize>,
) -> bool {
    let body = owner.body.as_str();
    // The nesting budget keeps a deeply nested body from overflowing the
    // parser's stack; a refused or broken body keeps its probe.
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(body) else {
        return false;
    };
    let line_of = |offset: usize| owner.start_line + body[..offset].matches('\n').count();
    let tree = parse.tree();
    let Some(statement) = tree
        .syntax()
        .descendants()
        .filter_map(ast::LetStmt::cast)
        .find(|let_stmt| {
            let range = let_stmt.syntax().text_range();
            line_of(usize::from(range.start())) <= line && line <= line_of(usize::from(range.end()))
        })
    else {
        return false;
    };
    let Some(names) = statement.pat().and_then(|pattern| bound_names(&pattern)) else {
        return false;
    };
    // A block (also a closure's block body), `if`, `match` or macro
    // initializer holds statements or tokens of its own, which may be the
    // changed behavior. An expression closure (`|a, b| cmp(a, b)`) does not.
    let Some(initializer) = statement.initializer() else {
        return false;
    };
    if statement.let_else().is_some()
        || initializer.syntax().descendants().any(|node| {
            matches!(
                node.kind(),
                SyntaxKind::BLOCK_EXPR
                    | SyntaxKind::IF_EXPR
                    | SyntaxKind::MATCH_EXPR
                    | SyntaxKind::MACRO_CALL
            )
        })
    {
        return false;
    }
    let end = usize::from(statement.syntax().text_range().end());
    let end_line = line_of(end);
    let mut read_lines = BTreeSet::new();
    for token in tree
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| usize::from(token.text_range().start()) >= end)
    {
        // An inline format capture (`format!("{total}")`, `"{total:>4}"`)
        // reads the binding inside a string token. Every string that spells
        // one counts as a read on each line it spans, `{{total}}` included:
        // over-counting only keeps a probe (#21332 review).
        if matches!(
            token.kind(),
            SyntaxKind::STRING | SyntaxKind::BYTE_STRING | SyntaxKind::C_STRING
        ) && names.iter().any(|name| spells_capture(token.text(), name))
        {
            let range = token.text_range();
            let (first, last) = (
                line_of(usize::from(range.start())),
                line_of(usize::from(range.end())),
            );
            if first <= end_line || (first..=last).any(|at| !classified.contains(&at)) {
                return false;
            }
            read_lines.extend(first..=last);
            continue;
        }
        if token.kind() == SyntaxKind::IDENT && names.contains(token.text()) {
            // A later pattern of the same name rebinds it (a shadowing `let`,
            // a closure or match binder): what follows may read another value.
            if token
                .parent()
                .is_some_and(|parent| parent.kind() == SyntaxKind::NAME)
            {
                return false;
            }
            let at = line_of(usize::from(token.text_range().start()));
            if at == end_line || !classified.contains(&at) {
                return false;
            }
            read_lines.insert(at);
        }
    }
    !read_lines.is_empty()
}

/// Whether `text` holds `{name}` or `{name:`, an inline format capture of
/// `name`.
fn spells_capture(text: &str, name: &str) -> bool {
    text.match_indices('{').any(|(at, _)| {
        text[at + 1..]
            .strip_prefix(name)
            .is_some_and(|rest| rest.starts_with('}') || rest.starts_with(':'))
    })
}

/// The names a plain (`x`, `mut x`) or tuple (`(a, mut b)`) pattern binds;
/// `None` for any other pattern.
fn bound_names(pattern: &ast::Pat) -> Option<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    let mut collect = |pattern: ast::Pat| -> Option<()> {
        let ast::Pat::IdentPat(ident) = pattern else {
            return None;
        };
        if ident.ref_token().is_some() || ident.pat().is_some() {
            return None;
        }
        let name = ident.name()?.text().to_string();
        (!name.starts_with("r#")).then_some(())?;
        names.insert(name);
        Some(())
    };
    match pattern {
        ast::Pat::TuplePat(tuple) => {
            for field in tuple.fields() {
                collect(field)?;
            }
        }
        other => collect(other.clone())?,
    }
    (!names.is_empty()).then_some(names)
}

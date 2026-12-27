//! Same-file `macro_rules!` assertion wrappers called from test bodies
//! (#9122).
//!
//! A test crate often hides its assertion behind a local macro:
//!
//! ```text
//! macro_rules! assert_next_eq {
//!     ($io:ident, $expect:expr) => {{ assert_eq!(next($io), $expect); }};
//! }
//!
//! #[test]
//! fn reads_frame() { assert_next_eq!(io, b"abc"); }
//! ```
//!
//! The parser sees the call as an opaque token tree, so the test read as
//! having no assertion. This module is not a macro evaluator. It reports,
//! per test, the statement-level calls of a local macro together with the
//! macro's transcriber text, and refuses everything it cannot attribute:
//!
//! - the definition is the only macro of that name anywhere in the file,
//!   sits at item position behind no `cfg` other than `cfg(test)`, precedes the call and encloses
//!   it, and no `use` imports the name. A definition that is a direct
//!   statement of a function body is read the same way but reaches only the
//!   calls after it in that body (#17763); a name defined in several
//!   function bodies resolves per body, and any other definition of the name
//!   (module level, `macro` item) makes it ambiguous and reads nothing;
//! - the call is a plain statement of the test function's own body: not in
//!   a closure, `async` or nested block, branch, loop, nested `fn` or
//!   another macro's input, and it carries no attribute.
//!
//! What the transcriber proves is decided by the facts layer
//! (`facts::test_helpers`), which reads the transcriber text and never grades
//! it above what the text itself shows.

use ra_ap_syntax::ast::{self, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode};
use std::collections::{BTreeMap, BTreeSet};

use super::local_test_macros::{
    in_definition_scope, inner_elements, is_item_position, local_macro_names,
};
use super::nesting::parse_clean_source_file;
use super::owner_pin::supported_item_context;
use super::ra::LineIndex;

/// One statement-level call of a same-file macro from a test function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocalMacroCall {
    pub macro_name: String,
    /// Name of the enclosing function.
    pub function: String,
    /// 1-based lines of the call statement in the file.
    pub start_line: usize,
    pub end_line: usize,
    /// Source text of the call.
    pub text: String,
    /// Every arm of the macro.
    pub arms: Vec<MacroArm>,
}

/// One `matcher => transcriber` arm, delimiters included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MacroArm {
    pub matcher: String,
    pub transcriber: String,
}

/// [`local_macro_calls`] for many file sources, memoized per run (#12947):
/// each overlapping index of one diff run credits the same test files, and
/// this full-file parse was repeated for every one of them. Misses run on
/// the rayon pool.
pub(crate) fn local_macro_calls_many(sources: &[&str]) -> Vec<Vec<LocalMacroCall>> {
    super::run_memo::memoize_many(
        super::run_memo::Product::LocalMacroCalls,
        sources,
        local_macro_calls,
    )
}

/// Every attributable statement-level call of a same-file macro.
pub(crate) fn local_macro_calls(source: &str) -> Vec<LocalMacroCall> {
    if !source.contains("macro_rules") {
        return Vec::new();
    }
    let Some(parse) = parse_clean_source_file(source) else {
        return Vec::new();
    };
    local_macro_calls_in(&parse.tree(), &LineIndex::new(source))
}

pub(super) fn local_macro_calls_in(
    root: &ast::SourceFile,
    lines: &LineIndex,
) -> Vec<LocalMacroCall> {
    let (definitions, imported) = definitions(root.syntax());
    if definitions.is_empty() {
        return Vec::new();
    }
    let mut calls = Vec::new();
    for call in root.syntax().descendants().filter_map(ast::MacroCall::cast) {
        let Some(name) = call.path().map(|path| path.syntax().text().to_string()) else {
            continue;
        };
        let Some(candidates) = definitions.get(&name) else {
            continue;
        };
        // Textual scope: the definitions that precede the call and enclose
        // it. A function-local definition is visible to its own function
        // only (#17763); two in scope at once shadow each other, which is
        // not read.
        let mut in_scope = candidates
            .iter()
            .filter(|(definition, _)| in_definition_scope(&call, definition));
        let (Some((_, arms)), None) = (in_scope.next(), in_scope.next()) else {
            continue;
        };
        if imported.contains(&name) || call.attrs().next().is_some() {
            continue;
        }
        let Some(function) = call.syntax().ancestors().find_map(ast::Fn::cast) else {
            continue;
        };
        let Some(function_name) = function.name() else {
            continue;
        };
        if !is_plain_statement_of(call.syntax(), &function) {
            continue;
        }
        let range = call.syntax().text_range();
        calls.push(LocalMacroCall {
            macro_name: name,
            function: function_name.text().to_string(),
            start_line: lines.line(range.start()),
            end_line: lines.line_for_range_end(range.end()),
            text: call.syntax().text().to_string(),
            arms: arms.clone(),
        });
    }
    calls
}

/// The usable definitions of one name, each with the transcriber text of its
/// arms. One entry unless every definition is function-local (#17763).
type Definitions = BTreeMap<String, Vec<(ast::MacroRules, Vec<MacroArm>)>>;

/// A `macro_rules!` that is a direct statement of a function body: visible
/// from its definition to the end of that body only (#17763).
fn is_function_local(rule: &SyntaxNode) -> bool {
    let function = rule
        .parent()
        .filter(|parent| parent.kind() == SyntaxKind::STMT_LIST)
        .and_then(|list| list.parent())
        .filter(|block| ast::BlockExpr::can_cast(block.kind()))
        .and_then(|block| block.parent())
        .filter(|function| ast::Fn::can_cast(function.kind()));
    function
        .is_some_and(|function| is_item_position(&function) && supported_item_context(&function))
}

/// Scoped, un-gated definitions and the names a `use` imports. A name is
/// usable when exactly one definition of it exists in the file, or when every
/// definition of it is function-local (each then reaches its own body only).
fn definitions(root: &SyntaxNode) -> (Definitions, BTreeSet<String>) {
    let (counts, imported) = local_macro_names(root);
    let rules = root
        .descendants()
        .filter_map(ast::MacroRules::cast)
        .collect::<Vec<_>>();
    // Every definition of the name (a `macro` item counts too) is a
    // function-local `macro_rules!`.
    let all_local = |name: &str| {
        let locals = rules
            .iter()
            .filter(|rule| {
                rule.name()
                    .is_some_and(|rule_name| rule_name.text() == name)
            })
            .filter(|rule| is_function_local(rule.syntax()))
            .count();
        counts.get(name) == Some(&locals)
    };
    let mut found = Definitions::new();
    // Names with a function-local definition that is not read (gated, an
    // unreadable transcriber): it may shadow a read one in the same body, so
    // the name reads nothing anywhere.
    let mut refused_local = BTreeSet::new();
    for rule in rules.iter().cloned() {
        let Some(name) = rule.name().map(|name| name.text().to_string()) else {
            continue;
        };
        let local = is_function_local(rule.syntax());
        if (counts.get(&name) != Some(&1) && !(local && all_local(&name)))
            || name.starts_with("r#")
            || !(local
                || (is_item_position(rule.syntax()) && supported_item_context(rule.syntax())))
            || rule.attrs().any(|attr| {
                // `#[macro_export]` and `#[macro_use]` do not change the
                // textual scope read here; any other attribute may gate it.
                !attr.path().is_some_and(|path| {
                    path.syntax().text() == "macro_export" || path.syntax().text() == "macro_use"
                }) && !is_cfg_test(&attr)
            })
        {
            if local {
                refused_local.insert(name);
            }
            continue;
        }
        if let Some(arms) = transcribers(&rule) {
            found.entry(name).or_default().push((rule, arms));
        } else if local {
            refused_local.insert(name);
        }
    }
    found.retain(|name, _| !refused_local.contains(name));
    (found, imported)
}

/// `#[cfg(test)]`, exactly. A `#[test]` function exists only in a test build,
/// so a `cfg(test)` definition is always in scope for the calls read here.
fn is_cfg_test(attr: &ast::Attr) -> bool {
    attr.syntax()
        .text()
        .to_string()
        .split_whitespace()
        .collect::<String>()
        == "#[cfg(test)]"
}

/// The transcriber text of every arm; `None` for any unexpected layout.
fn transcribers(definition: &ast::MacroRules) -> Option<Vec<MacroArm>> {
    let body = definition.token_tree()?;
    let elements = inner_elements(body.syntax());
    let mut arms = Vec::new();
    let mut index = 0;
    while index < elements.len() {
        let matcher = elements.get(index)?;
        let eq = elements.get(index + 1)?;
        let gt = elements.get(index + 2)?;
        let transcriber = elements.get(index + 3)?;
        if matcher.as_node().is_none()
            || eq.kind() != SyntaxKind::EQ
            || gt.kind() != SyntaxKind::R_ANGLE
        {
            return None;
        }
        arms.push(MacroArm {
            matcher: matcher.as_node()?.text().to_string(),
            transcriber: transcriber.as_node()?.text().to_string(),
        });
        index += 4;
        if elements
            .get(index)
            .is_some_and(|separator| separator.kind() == SyntaxKind::SEMICOLON)
        {
            index += 1;
        }
    }
    (!arms.is_empty()).then_some(arms)
}

/// Whether `call` is a plain statement of `function`'s own body block, with
/// no closure, branch, loop, nested block, attribute or nested item between.
pub(super) fn is_plain_statement_of(call: &SyntaxNode, function: &ast::Fn) -> bool {
    let Some(body) = function.body() else {
        return false;
    };
    if call
        .children()
        .any(|child| child.kind() == SyntaxKind::ATTR)
    {
        return false;
    }
    for node in call.ancestors().skip(1) {
        if &node == body.syntax() {
            return true;
        }
        let plain = matches!(
            node.kind(),
            SyntaxKind::STMT_LIST | SyntaxKind::MACRO_EXPR | SyntaxKind::MACRO_STMTS
        ) || ast::ExprStmt::can_cast(node.kind());
        // An attribute on the statement or its expression (`#[cfg(..)]`) may
        // disable the call.
        if !plain
            || node
                .children()
                .any(|child| child.kind() == SyntaxKind::ATTR)
        {
            return false;
        }
    }
    false
}

#[cfg(test)]
mod tests;

//! Whether a test file's own `macro_rules!` can put a new type-namespace
//! name at module scope (#17827).
//!
//! A test file that defines a macro, or calls one in item position, may
//! splice items this scan does not read, so a crate-qualified path
//! (`itoa::Buffer::new()`) is not trusted to start at the crate: the macro
//! could emit `mod itoa`. itoa's own tests are written that way
//! (`macro_rules! test { .. #[test] fn $name() { .. } }`), which untyped
//! every test of the file, the plain ones included.
//!
//! Only an item introduced by `mod`, `use`, `extern crate`, `struct`, `enum`,
//! `union`, `trait` or `type` can rebind the first segment of a path. So a
//! file is cleared when every token a module-scope expansion can hold is in
//! view and none of them is one of those keywords:
//!
//! - every macro definition is a `macro_rules!` with a name unique in the
//!   file, and its tokens hold none of the keywords;
//! - every item-position macro call names such a definition, spelled before
//!   it, by its bare name, and its argument tokens hold none of the keywords
//!   and do not spell the probed name;
//! - no token run in either is a call of a macro other than those
//!   definitions and a closed set of standard expression macros (an unread
//!   macro could emit anything), and no call is spelled through a
//!   metavariable.
//!
//! Anything else keeps the refusal.

use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, SyntaxToken,
    ast::{self, HasName},
};
use std::collections::BTreeMap;

/// Keywords that start an item or import able to bind a type-namespace name.
const TYPE_NAMESPACE_BINDERS: [&str; 10] = [
    "mod",
    "use",
    "extern",
    "struct",
    "enum",
    "union",
    "trait",
    "type",
    "macro",
    "macro_rules",
];

/// Standard macros that expand to expressions or statements, never to items
/// that bind a type-namespace name at module scope.
const STANDARD_EXPRESSION_MACROS: [&str; 20] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "panic",
    "unreachable",
    "unimplemented",
    "todo",
    "format",
    "print",
    "println",
    "eprint",
    "eprintln",
    "write",
    "writeln",
    "vec",
    "matches",
    "stringify",
];

/// Whether the macros `source` defines and calls in item position cannot
/// rebind `name` as the first segment of a path. `false` when the file does
/// not parse or any macro in it is not fully in view.
pub(in crate::analysis::classify) fn local_macros_cannot_rebind_path_root(
    source: &str,
    name: &str,
) -> bool {
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return false;
    };
    let root = parse.tree().syntax().clone();
    let mut definitions: BTreeMap<String, Vec<ast::MacroRules>> = BTreeMap::new();
    for node in root.descendants() {
        if ast::MacroDef::can_cast(node.kind()) {
            return false;
        }
        if let Some(rules) = ast::MacroRules::cast(node) {
            let Some(rule_name) = rules.name() else {
                return false;
            };
            definitions
                .entry(unraw(rule_name.text()).to_string())
                .or_default()
                .push(rules);
        }
    }
    if definitions.values().any(|rules| rules.len() != 1) {
        return false;
    }
    let is_local = |callee: &str| definitions.contains_key(callee);
    for rules in definitions.values().flatten() {
        let Some(tree) = rules.token_tree() else {
            return false;
        };
        if !tokens_bind_no_type_name(tree.syntax(), None, &is_local) {
            return false;
        }
    }
    for call in root.descendants().filter_map(ast::MacroCall::cast) {
        // A call inside a definition or another call is token text, already
        // read above or below as part of its enclosing tree.
        let item_position = call.syntax().parent().is_some_and(|parent| {
            ast::SourceFile::can_cast(parent.kind())
                || ast::ItemList::can_cast(parent.kind())
                || ast::MacroItems::can_cast(parent.kind())
        });
        if !item_position {
            continue;
        }
        let Some(path) = call.path() else {
            return false;
        };
        let bare_name = path
            .qualifier()
            .is_none()
            .then(|| path.segment())
            .flatten()
            .and_then(|segment| segment.name_ref())
            .map(|callee| unraw(callee.text()).to_string());
        let Some(definition) = bare_name
            .as_deref()
            .and_then(|callee| definitions.get(callee))
            .and_then(|rules| rules.first())
        else {
            return false;
        };
        if definition.syntax().text_range().end() > call.syntax().text_range().start() {
            return false;
        }
        let Some(arguments) = call.token_tree() else {
            return false;
        };
        if !tokens_bind_no_type_name(arguments.syntax(), Some(name), &is_local) {
            return false;
        }
    }
    true
}

/// Whether the tokens under `tree` hold no type-namespace binder keyword, no
/// call of a macro that is not in view, and (when given) no `forbidden_name`.
fn tokens_bind_no_type_name(
    tree: &SyntaxNode,
    forbidden_name: Option<&str>,
    is_local: &dyn Fn(&str) -> bool,
) -> bool {
    let tokens: Vec<SyntaxToken> = tree
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    for (position, token) in tokens.iter().enumerate() {
        let text = unraw(token.text());
        if TYPE_NAMESPACE_BINDERS.contains(&text) || forbidden_name == Some(text) {
            return false;
        }
        let followed_by_bang = tokens
            .get(position + 1)
            .is_some_and(|next| next.kind() == SyntaxKind::BANG);
        let then_delimiter = tokens.get(position + 2).is_some_and(|next| {
            matches!(
                next.kind(),
                SyntaxKind::L_PAREN | SyntaxKind::L_BRACK | SyntaxKind::L_CURLY
            )
        });
        if !(followed_by_bang && then_delimiter) {
            continue;
        }
        // `name!(..)`, `name![..]` or `name!{..}`: a macro call.
        let is_word = text
            .chars()
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
            && !text.is_empty();
        let through_metavariable = position
            .checked_sub(1)
            .and_then(|before| tokens.get(before))
            .is_some_and(|before| before.kind() == SyntaxKind::DOLLAR);
        let through_path = position
            .checked_sub(1)
            .and_then(|before| tokens.get(before))
            .is_some_and(|before| matches!(before.kind(), SyntaxKind::COLON2 | SyntaxKind::COLON));
        if !is_word
            || through_metavariable
            || through_path
            || !(is_local(text) || STANDARD_EXPRESSION_MACROS.contains(&text))
        {
            return false;
        }
    }
    true
}

fn unraw(text: &str) -> &str {
    text.strip_prefix("r#").unwrap_or(text)
}

#[cfg(test)]
mod tests;

//! A macro that may give `Option` or `Result` another meaning (#21901).
//!
//! [`super::wrapper`] takes the owner's declared `Option<..>` / `Result<..>`
//! for the standard type once no workspace item declares the name and the
//! owner's file imports nothing else under it. A macro call can do either
//! without spelling it where those scans look:
//!
//! ```text
//! macro_rules! mk { ($n:ident) => { pub struct $n<T>(pub T); /* .. */ }; }
//! mk!(Option);
//! ```
//!
//! Where the name is spelled does not settle it: the call may reach `mk!`
//! through a wrapper, a rename, a macro handed over by name, a generated
//! macro or an included file. So each module-level macro call of the owner's
//! file is judged by what its definitions can write, and the unwrapped pin
//! is withheld unless every such call is shown to write no item of the name:
//!
//! - A call of workspace `macro_rules!` definitions (every definition of the
//!   called name, or of the name a `use` of the file renames) keeps the pin
//!   when each definition holds no `use` or `extern crate`, calls nothing but
//!   the listed standard macros that expand to an expression, and, if the
//!   call hands over the name or an item keyword, declares nothing from a
//!   metavariable (`struct $n`).
//! - A call of a macro the workspace does not define (another crate's)
//!   keeps the pin unless it is `include!`, is handed the name or an item
//!   keyword, or the workspace has a macro that defines macros.
//! - Arguments that hold another macro call withhold either way.
//!
//! A literal `struct Option` inside a definition is already counted by the
//! workspace type-name table. A macro call inside a function body or an
//! `impl` writes no item of the owner's module and is not read.
//!
//! Not read: a macro of another crate that declares the name without being
//! handed it, an attribute or derive macro, and a macro call in the file of
//! a parent module reached by `use super::*;`.

use super::super::super::super::rust_index::RustIndex;
use super::super::super::reveal::flattened_use_paths;
use ra_ap_syntax::ast::HasName;
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, T, ast};
use std::collections::BTreeMap;

/// Standard macros that expand to an expression or to nothing, so a call of
/// one writes no item. Each counts only while the workspace defines no
/// `macro_rules!` of its name.
const EXPRESSION_MACROS: [&str; 30] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "cfg",
    "column",
    "compile_error",
    "concat",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "env",
    "eprint",
    "eprintln",
    "file",
    "format",
    "format_args",
    "line",
    "matches",
    "module_path",
    "option_env",
    "panic",
    "print",
    "println",
    "stringify",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "write",
    "writeln",
];

/// What one `macro_rules!` definition can write: whether it holds a `use`,
/// an `extern crate` or a call that cannot be named; the macros it calls;
/// and whether it declares a type from a metavariable.
type Definition = (bool, Vec<String>, bool);

/// Every workspace `macro_rules!` definition by name, and whether some macro
/// of the workspace may define macros this table does not list.
type Definitions = (BTreeMap<String, Vec<Definition>>, bool);

/// Whether a module-level macro call of `source` (the owner's file at
/// `file`) may declare or import `std_type` in a module of that file.
pub(super) fn module_macro_may_bind(
    file: &std::path::Path,
    source: &str,
    std_type: &str,
    index: &RustIndex,
) -> bool {
    // One answer per file and name: the assertion that asks is one of many.
    index.call_identity_memos.memo_flag(
        format!("macro-made-name {std_type} {}", file.display()),
        || may_bind(source, std_type, index),
    )
}

fn may_bind(source: &str, std_type: &str, index: &RustIndex) -> bool {
    if !source.contains('!') {
        return false;
    }
    let parsed = ast::SourceFile::parse(source, ra_ap_syntax::Edition::CURRENT);
    let calls: Vec<ast::MacroCall> = parsed
        .syntax_node()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|call| {
            call.syntax().parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    SyntaxKind::SOURCE_FILE | SyntaxKind::ITEM_LIST
                )
            })
        })
        .collect();
    if calls.is_empty() {
        return false;
    }
    let (definitions, defines_macros) = workspace_definitions(index);
    let uses = flattened_use_paths(source);
    calls.iter().any(|call| {
        let Some(name) = call
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .map(|name| name.text().trim_start_matches("r#").to_string())
        else {
            return true;
        };
        // Identifiers compare after normalization, which is not done here.
        if !name.is_ascii() {
            return true;
        }
        let arguments = call
            .token_tree()
            .map(|tree| tokens(tree.syntax()))
            .unwrap_or_default();
        let (unnamed, nested) = called_macros(&arguments);
        if unnamed
            || nested
                .iter()
                .any(|inner| !expression_macro(inner, definitions))
        {
            return true;
        }
        let handed = arguments.iter().any(|(kind, text)| {
            matches!(
                kind,
                T![struct] | T![enum] | T![type] | T![use] | T![extern] | T![mod]
            ) || (*kind == SyntaxKind::IDENT
                && [std_type, "union"].contains(&text.trim_start_matches("r#")))
        });
        // The called name, and any name a `use` of the file binds it from.
        let mut called = vec![name.clone()];
        for import in &uses {
            let last = import.path.rsplit("::").next().unwrap_or("");
            if import.alias.as_deref().unwrap_or(last) == name {
                called.push(last.trim_start_matches("r#").to_string());
            }
        }
        let known: Vec<&Definition> = called
            .iter()
            .filter_map(|called| definitions.get(called))
            .flatten()
            .collect();
        if known.is_empty() {
            let bare = call.path().is_some_and(|path| {
                path.qualifier().is_none() && path.coloncolon_token().is_none()
            });
            return *defines_macros
                || name == "include"
                || (handed && !(bare && name == "thread_local"));
        }
        known.into_iter().any(|(writes_import, inner, declares)| {
            *writes_import
                || inner
                    .iter()
                    .any(|inner| !expression_macro(inner, definitions))
                || (handed && *declares)
        })
    })
}

fn expression_macro(name: &str, definitions: &BTreeMap<String, Vec<Definition>>) -> bool {
    EXPRESSION_MACROS.contains(&name) && !definitions.contains_key(name)
}

fn workspace_definitions(index: &RustIndex) -> &Definitions {
    index.call_identity_memos.macro_definitions(|| {
        let mut definitions: BTreeMap<String, Vec<Definition>> = BTreeMap::new();
        let mut defines_macros = false;
        for facts in index.files().values() {
            if !facts.source.contains("macro_rules") {
                continue;
            }
            let parsed = ast::SourceFile::parse(&facts.source, ra_ap_syntax::Edition::CURRENT);
            let mut listed = 0usize;
            for rule in parsed
                .syntax_node()
                .descendants()
                .filter_map(ast::MacroRules::cast)
            {
                listed += 1;
                let body = rule
                    .token_tree()
                    .map(|tree| tokens(tree.syntax()))
                    .unwrap_or_default();
                let Some(name) = rule
                    .name()
                    .map(|name| name.text().trim_start_matches("r#").to_string())
                else {
                    defines_macros = true;
                    continue;
                };
                let (unnamed, inner) = called_macros(&body);
                defines_macros |= inner.iter().any(|inner| inner == "macro_rules");
                let writes_import = unnamed
                    || body
                        .iter()
                        .any(|(kind, _)| matches!(kind, T![use] | T![extern]));
                let declares = body.windows(2).any(|pair| {
                    (matches!(pair[0].0, T![struct] | T![enum] | T![type])
                        || (pair[0].0 == SyntaxKind::IDENT && pair[0].1 == "union"))
                        && pair[1].0 == T![$]
                });
                definitions
                    .entry(name)
                    .or_default()
                    .push((writes_import, inner, declares));
            }
            // A definition spelled inside another macro's arguments is tokens,
            // not an item: it is not listed above.
            let spelled = tokens(&parsed.syntax_node())
                .iter()
                .filter(|(kind, text)| *kind == SyntaxKind::IDENT && text == "macro_rules")
                .count();
            defines_macros |= spelled > listed;
        }
        (definitions, defines_macros)
    })
}

/// The tokens of `node`, comments and whitespace left out.
fn tokens(node: &SyntaxNode) -> Vec<(SyntaxKind, String)> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| (token.kind(), token.text().to_string()))
        .collect()
}

/// The macros `tokens` call (`name!(`, `name![`, `name!{`): whether some
/// call's name cannot be read as one bare identifier (a path, a
/// metavariable, a group), and the names of the others.
fn called_macros(tokens: &[(SyntaxKind, String)]) -> (bool, Vec<String>) {
    let mut unnamed = false;
    let mut names = Vec::new();
    for at in 1..tokens.len() {
        let opens = tokens
            .get(at + 1)
            .is_some_and(|(next, _)| matches!(next, T!['('] | T!['['] | T!['{']));
        if tokens[at].0 != T![!] || !opens {
            continue;
        }
        let (kind, text) = &tokens[at - 1];
        match kind {
            SyntaxKind::IDENT => {
                // `::`, also as the two `:` tokens a token tree holds, or a
                // metavariable. One `:` (`field: vec![..]`) precedes a bare name.
                let before = |back: usize| at.checked_sub(back).map(|index| tokens[index].0);
                let qualified = match before(2) {
                    Some(T![::] | T![$]) => true,
                    Some(T![:]) => before(3) == Some(T![:]),
                    _ => false,
                };
                if qualified || !text.is_ascii() {
                    unnamed = true;
                } else {
                    names.push(text.trim_start_matches("r#").to_string());
                }
            }
            // `$m!(..)`, `$($m)!(..)` and the like.
            T![')'] | T![']'] | T!['}'] | T![$] => unnamed = true,
            // Anything else before `!(` is an operand's negation.
            _ => {}
        }
    }
    (unnamed, names)
}

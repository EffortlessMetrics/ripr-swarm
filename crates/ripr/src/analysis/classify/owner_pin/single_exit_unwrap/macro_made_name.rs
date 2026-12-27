//! A macro that may give `Option` or `Result` another meaning (#21901).
//!
//! [`super::wrapper`] takes the owner's declared `Option<..>` / `Result<..>`
//! for the standard type once no workspace item declares the name and the
//! owner's file imports nothing else under it. A macro can do either without
//! spelling it where those scans look:
//!
//! ```text
//! macro_rules! mk { ($n:ident) => { pub struct $n<T>(pub T); /* .. */ }; }
//! mk!(Option);
//! ```
//!
//! The declared name arrives as a token of the call. The same holds for a
//! macro whose expansion is `use other::Maybe as $n;`, and for a wrapper
//! macro that names the type only inside its own definition.
//!
//! This reading only refuses. The owner's file is read, as the import check
//! beside it reads that file: a module-level macro call there withholds the
//! unwrapped pin when its arguments hold the name as a token, or when it
//! calls a workspace `macro_rules!` whose definition holds the name (directly
//! or through another workspace macro it calls). A macro call that never
//! meets the name keeps the pin, and so does one inside a function body or
//! an `impl`: an item written there is not in the owner's module.
//!
//! Not read: a macro defined outside the workspace that declares the name
//! without being handed it, an attribute or derive macro, and a macro call in
//! the file of a parent module reached by `use super::*;`.

use super::super::super::super::rust_index::RustIndex;
use super::super::whole_word_offsets;
use crate::analysis::extract::mask_comments_and_strings;
use ra_ap_syntax::{AstNode, SyntaxKind, ast};
use std::collections::{BTreeMap, BTreeSet};

/// The standard names [`super::wrapper`] reads, in table order.
const NAMES: [&str; 2] = ["Option", "Result"];

/// Per standard name, the workspace `macro_rules!` names whose definition
/// holds it. Built once per index.
type NamingMacros = [BTreeSet<String>; 2];

/// Whether a module-level macro call of `source` (the owner's file) may
/// declare or import `std_type` in a module of that file.
pub(super) fn module_macro_may_bind(source: &str, std_type: &str, index: &RustIndex) -> bool {
    // Every macro call has a `!`; most files that reach here have none at
    // module level, and the parse is the costly part.
    if !source.contains('!') {
        return false;
    }
    let Some(slot) = NAMES.iter().position(|name| *name == std_type) else {
        return true;
    };
    let file = ast::SourceFile::parse(source, ra_ap_syntax::Edition::CURRENT);
    let mut calls = file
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
        .peekable();
    if calls.peek().is_none() {
        return false;
    }
    let naming = &naming_macros(index)[slot];
    calls.any(|call| {
        let handed = call.token_tree().is_some_and(|tree| {
            tree.syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .any(|token| {
                    token.kind() == SyntaxKind::IDENT
                        && token.text().trim_start_matches("r#") == std_type
                })
        });
        let called = call
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .map(|name| name.text().trim_start_matches("r#").to_string());
        // A call whose name cannot be read is not known to miss the name.
        handed || called.is_none_or(|name| naming.contains(&name))
    })
}

fn naming_macros(index: &RustIndex) -> &NamingMacros {
    index.call_identity_memos.naming_macros(|| {
        // Each workspace `macro_rules!` name with its definitions' text.
        let mut bodies: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for facts in index.files().values() {
            if !facts.source.contains("macro_rules") {
                continue;
            }
            let masked = mask_comments_and_strings(&facts.source);
            for (name, body) in macro_rules_definitions(&masked) {
                bodies.entry(name).or_default().push(body.to_string());
            }
        }
        NAMES.map(|std_type| {
            let mut naming: BTreeSet<String> = bodies
                .iter()
                .filter(|(_, texts)| {
                    texts
                        .iter()
                        .any(|text| !whole_word_offsets(text, std_type).is_empty())
                })
                .map(|(name, _)| name.clone())
                .collect();
            // A macro that calls a naming macro hands the name on.
            loop {
                let more: Vec<String> = bodies
                    .iter()
                    .filter(|(name, texts)| {
                        !naming.contains(*name)
                            && texts
                                .iter()
                                .any(|text| naming.iter().any(|inner| calls_macro(text, inner)))
                    })
                    .map(|(name, _)| name.clone())
                    .collect();
                if more.is_empty() {
                    break naming;
                }
                naming.extend(more);
            }
        })
    })
}

/// Whether masked `text` holds `name` followed by `!`.
fn calls_macro(text: &str, name: &str) -> bool {
    whole_word_offsets(text, name)
        .into_iter()
        .any(|offset| text[offset + name.len()..].trim_start().starts_with('!'))
}

/// Each `macro_rules! name <group>` of masked `text`: the name and the text
/// of its delimited group. A definition whose group never closes runs to the
/// end of the text.
fn macro_rules_definitions(masked: &str) -> Vec<(String, &str)> {
    let mut found = Vec::new();
    for offset in whole_word_offsets(masked, "macro_rules") {
        let after = masked[offset + "macro_rules".len()..].trim_start();
        let Some(after) = after.strip_prefix('!') else {
            continue;
        };
        let after = after.trim_start();
        let after = after.strip_prefix("r#").unwrap_or(after);
        let name_end = after
            .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
            .unwrap_or(after.len());
        let (name, rest) = after.split_at(name_end);
        if name.is_empty() {
            continue;
        }
        let mut depth = 0usize;
        let mut end = rest.len();
        for (at, ch) in rest.char_indices() {
            match ch {
                '{' | '(' | '[' => depth += 1,
                '}' | ')' | ']' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = at + ch.len_utf8();
                        break;
                    }
                }
                // No group opened: not a definition's shape; read to the end.
                ';' if depth == 0 => break,
                _ => {}
            }
        }
        found.push((name.to_string(), &rest[..end]));
    }
    found
}

//! Names the workspace gives a module or a constant-making macro (#20056).
//!
//! A `use` path is read by its spelling: `Kind::*` and `Consts::*` look like
//! globs of an enum's variants because the segment before `*` is CamelCase.
//! Rust lets a module carry such a name (`mod Consts`, `use other as Stuff`),
//! and a constant it holds then shadows the variant of the same name. In the
//! same way, a module that invokes a macro another file defines may gain a
//! constant its own items do not show. Both answers come from the workspace
//! index, read on first use and kept for the run.
//!
//! The names are not tied to the module that declares them. A workspace that
//! holds both `enum Kind` and `mod Kind` reads neither spelling as the enum,
//! which loses credit rather than granting it.

use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::RustIndex;
use ra_ap_syntax::{
    AstNode, SyntaxKind, ast,
    ast::{HasModuleItem, HasName},
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

/// The run's answers, held with the index's other name memos.
#[derive(Clone, Debug, Default)]
pub(crate) struct WorkspaceNameMemos {
    modules: OnceLock<Arc<BTreeSet<String>>>,
    constant_macros: OnceLock<BTreeSet<String>>,
}

/// Every name that starts with an uppercase letter and that the workspace
/// gives a module: `mod Consts`, `use other as Stuff`, `extern crate m as M`.
pub(super) fn uppercase_modules(index: &RustIndex) -> Arc<BTreeSet<String>> {
    Arc::clone(
        index
            .call_identity_memos
            .workspace_names
            .modules
            .get_or_init(|| {
                let mut modules = BTreeSet::new();
                let mut renames = Vec::new();
                for facts in index.files().values() {
                    collect_modules(&facts.source, &mut modules, &mut renames);
                }
                resolve_renames(&mut modules, &renames, |keyword, name| {
                    index
                        .files()
                        .values()
                        .any(|facts| declares(&facts.source, keyword, name))
                });
                Arc::new(modules)
            }),
    )
}

/// Adds each new name that `renames` gives a module. `declared` answers
/// whether the workspace declares an item of that keyword and name.
fn resolve_renames(
    modules: &mut BTreeSet<String>,
    renames: &[(String, String)],
    declared: impl Fn(&str, &str) -> bool,
) {
    // A lowercase item renamed to CamelCase is a module or crate, or an item
    // (`fn`, a primitive) that no `use` path can go through. The exception is
    // an enum with a lowercase name (`pub use kind as Kind;`).
    for (target, alias) in renames {
        if !starts_uppercase(target) && (declared("mod", target) || !declared("enum", target)) {
            modules.insert(alias.clone());
        }
    }
    // `use Consts as Stuff;` names a module only once `Consts` does.
    loop {
        let before = modules.len();
        for (target, alias) in renames {
            if modules.contains(target) {
                modules.insert(alias.clone());
            }
        }
        if modules.len() == before {
            break;
        }
    }
}

/// Whether `source` declares an item of this kind and name, outside comments
/// and strings.
fn declares(source: &str, keyword: &str, name: &str) -> bool {
    let spells = |text: &str| names_after(text, keyword).any(|(_, found)| found == name);
    spells(source) && spells(&mask_comments_and_strings(source))
}

fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn starts_uppercase(name: &str) -> bool {
    name.starts_with(|ch: char| ch.is_ascii_uppercase())
}

/// The name after `keyword` at each place `text` spells it as a word.
fn names_after<'a>(text: &'a str, keyword: &'a str) -> impl Iterator<Item = (usize, &'a str)> {
    text.match_indices(keyword).filter_map(move |(at, _)| {
        if text[..at].chars().next_back().is_some_and(is_ident_char) {
            return None;
        }
        let rest = text[at + keyword.len()..].strip_prefix(char::is_whitespace)?;
        let rest = rest.trim_start();
        let rest = rest.strip_prefix("r#").unwrap_or(rest);
        let end = rest
            .find(|ch: char| !is_ident_char(ch))
            .unwrap_or(rest.len());
        Some((at, &rest[..end]))
    })
}

fn collect_modules(
    source: &str,
    modules: &mut BTreeSet<String>,
    renames: &mut Vec<(String, String)>,
) {
    let spells =
        |keyword: &str| names_after(source, keyword).any(|(_, name)| starts_uppercase(name));
    let (declares, renamed) = (spells("mod"), spells("as"));
    // Most files spell neither, and are not masked at all.
    if !declares && !renamed {
        return;
    }
    let masked = mask_comments_and_strings(source);
    if declares {
        modules.extend(
            names_after(&masked, "mod")
                .filter(|(_, name)| starts_uppercase(name))
                .map(|(_, name)| name.to_string()),
        );
    }
    if !renamed {
        return;
    }
    for import in super::flattened_use_paths(source) {
        let Some(alias) = import.alias.filter(|alias| starts_uppercase(plain(alias))) else {
            continue;
        };
        let path = import.path.strip_suffix("::self").unwrap_or(&import.path);
        let target = plain(path.rsplit("::").next().unwrap_or(""));
        renames.push((target.to_string(), plain(&alias).to_string()));
    }
    for (at, name) in names_after(&masked, "as") {
        let statement = masked[..at].rsplit([';', '}']).next().unwrap_or("");
        let mut words = statement.split_whitespace().rev();
        let _package = words.next();
        if starts_uppercase(name) && words.next() == Some("crate") && words.next() == Some("extern")
        {
            modules.insert(name.to_string());
        }
    }
}

fn plain(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}

/// Whether the workspace defines a `macro_rules!` of this name whose
/// expansion may hold a `const`, a `static` or a `use`.
pub(super) fn macro_may_bind_constant(index: &RustIndex, name: &str) -> bool {
    index
        .call_identity_memos
        .workspace_names
        .constant_macros
        .get_or_init(|| {
            let mut definitions = BTreeMap::new();
            let mut renames = Vec::new();
            for facts in index.files().values() {
                collect_macros(&facts.source, &mut definitions);
                collect_renames(&facts.source, &mut renames);
            }
            let mut binding: BTreeSet<String> = definitions
                .iter()
                .filter(|(_, body)| body.binds)
                .map(|(name, _)| name.clone())
                .collect();
            // A macro that invokes a binding macro binds as well, and so does
            // a new name for one (`use crate::d as define;`).
            loop {
                let before = binding.len();
                for (name, body) in &definitions {
                    if body.invokes.iter().any(|inner| binding.contains(inner)) {
                        binding.insert(name.clone());
                    }
                }
                for (target, alias) in &renames {
                    if binding.contains(target) {
                        binding.insert(alias.clone());
                    }
                }
                if binding.len() == before {
                    break;
                }
            }
            binding
        })
        .contains(name)
}

/// Every `use <path> as <name>` of `source`, as the item's own name and the
/// new one.
fn collect_renames(source: &str, renames: &mut Vec<(String, String)>) {
    if names_after(source, "as").next().is_none() {
        return;
    }
    for import in super::flattened_use_paths(source) {
        if let Some(alias) = &import.alias {
            let target = import.path.rsplit("::").next().unwrap_or("");
            renames.push((plain(target).to_string(), plain(alias).to_string()));
        }
    }
}

/// What the rules of every `macro_rules!` of one name write or accept.
#[derive(Default)]
struct MacroBody {
    /// A `const`, `static` or `use` token, or an `item`/`tt` fragment through
    /// which the caller passes one.
    binds: bool,
    /// Each macro the rules invoke.
    invokes: BTreeSet<String>,
}

fn collect_macros(source: &str, definitions: &mut BTreeMap<String, MacroBody>) {
    if !source.contains("macro_rules") {
        return;
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return;
    };
    let tree = parse.tree();
    // A macro defined inside a function body cannot be invoked at a module's
    // level, but one inside an inline module can (`#[macro_export]`).
    let mut pending: Vec<ast::Item> = tree.items().collect();
    while let Some(item) = pending.pop() {
        match item {
            ast::Item::Module(module) => {
                pending.extend(module.item_list().into_iter().flat_map(|list| list.items()));
            }
            ast::Item::MacroRules(rules) => {
                let (Some(name), Some(body)) = (rules.name(), rules.token_tree()) else {
                    continue;
                };
                let entry = definitions
                    .entry(plain(name.text()).to_string())
                    .or_default();
                read_macro_body(&body, entry);
            }
            _ => {}
        }
    }
}

fn read_macro_body(body: &ast::TokenTree, entry: &mut MacroBody) {
    let tokens: Vec<_> = body
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    let mut previous: Option<(SyntaxKind, String)> = None;
    for token in tokens {
        let kind = token.kind();
        let text = token.text().to_string();
        if let Some((before, word)) = &previous {
            if *before == SyntaxKind::COLON && matches!(text.as_str(), "item" | "tt") {
                entry.binds = true;
            }
            if kind == SyntaxKind::BANG && *before == SyntaxKind::IDENT {
                entry.invokes.insert(plain(word).to_string());
            }
        }
        if matches!(
            kind,
            SyntaxKind::CONST_KW | SyntaxKind::STATIC_KW | SyntaxKind::USE_KW
        ) {
            entry.binds = true;
        }
        previous = Some((kind, text));
    }
}

#[cfg(test)]
mod tests;

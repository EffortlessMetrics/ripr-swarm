//! The unconditional file loads a Rust file declares at item level (#19210).
//!
//! [`super::rust_module_tree_scan`] answers which files a file may reach, and
//! it keeps an edge a build may not satisfy (`#[cfg(feature = "x")] mod g;`)
//! because dropping credit for a file a build might load would read as
//! "never built". Granting a reading to a file needs the opposite
//! guarantee: the load happens in every build. This producer reports only
//! the loads that are structurally unconditional:
//!
//! - a direct child of the source file, not inside an inline module, a
//!   function body, a macro token tree or any other block;
//! - carrying no `cfg` or `cfg_attr` attribute;
//! - an out-of-line `mod name;` with default resolution or one plain literal
//!   `#[path = ".."]`.
//!
//! An `include!` is deliberately not reported: an included fragment's scopes
//! are its includer's, so no reading here may treat the fragment as a file of
//! its own.
//!
//! A file whose own inner attributes carry a `cfg` or `cfg_attr`
//! (`#![cfg(feature = "x")]`) is compiled only under that predicate, so it is
//! flagged `file_gated` and a consumer grants nothing through it. A parse
//! error answers `None`. Text in comments, strings and `macro_rules!` bodies
//! never counts: the scan reads the parse tree, not lines.

use ra_ap_syntax::{
    AstNode,
    ast::{self, HasAttrs, HasModuleItem, HasName},
};
use std::path::PathBuf;

use super::nesting::parse_clean_source_file;
use super::ra::path_target_from_attributes;
use crate::analysis::facts::ModulePathTarget;
use crate::analysis::facts::cfg_predicates::rust_ident_name;

/// One unconditional item-level `mod name;` load of another file: `path` is
/// `None` for default resolution, else the literal `#[path = ".."]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UnconditionalLoad {
    pub(crate) name: String,
    pub(crate) path: Option<PathBuf>,
}

/// The unconditional loads of one file and whether the file itself is gated.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct UnconditionalLoads {
    pub(crate) loads: Vec<UnconditionalLoad>,
    /// An inner `#![cfg(..)]` or `#![cfg_attr(..)]` makes the whole file
    /// conditional.
    pub(crate) file_gated: bool,
}

/// Whether `attr` is a `cfg` or `cfg_attr` attribute. Read from the attribute
/// text: a `cfg` predicate has no `Attr::path` in the parse tree.
fn is_conditional(attr: &ast::Attr) -> bool {
    let text = attr.syntax().text().to_string();
    let body = text
        .trim_start()
        .trim_start_matches('#')
        .trim_start()
        .trim_start_matches('!')
        .trim_start()
        .trim_start_matches('[')
        .trim_start();
    let head: String = body
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '#'))
        .collect();
    matches!(rust_ident_name(&head), "cfg" | "cfg_attr")
}

/// The structurally unconditional item-level loads of `text`, or `None` when
/// it does not parse cleanly.
pub(crate) fn rust_unconditional_top_level_loads(text: &str) -> Option<UnconditionalLoads> {
    let parse = parse_clean_source_file(text)?;
    let file = parse.tree();
    let mut found = UnconditionalLoads {
        loads: Vec::new(),
        file_gated: file.attrs().any(|attr| is_conditional(&attr)),
    };
    for item in file.items() {
        let ast::Item::Module(module) = item else {
            continue;
        };
        if module.item_list().is_some() || module.attrs().any(|attr| is_conditional(&attr)) {
            continue;
        }
        let Some(name) = module.name() else {
            continue;
        };
        let attributes = module
            .attrs()
            .map(|attr| attr.syntax().text().to_string())
            .collect::<Vec<_>>();
        let name = name.text().trim_start_matches("r#").to_string();
        match path_target_from_attributes(&attributes) {
            ModulePathTarget::Default => found.loads.push(UnconditionalLoad { name, path: None }),
            // A backslash names a different file on Windows.
            ModulePathTarget::Literal(path) if !path.contains('\\') => {
                found.loads.push(UnconditionalLoad {
                    name,
                    path: Some(PathBuf::from(path)),
                });
            }
            ModulePathTarget::Literal(_) | ModulePathTarget::Unknown => {}
        }
    }
    Some(found)
}

#[cfg(test)]
mod tests;

//! #10357: path-qualified audited macros in a helper wrapper.
//!
//! Each audited macro expands to a value built from its arguments, with no
//! `return`, `break`, `continue` or `?` of its own, so the wrapper keeps the
//! helper result the return scan reads. The expansions were read in the
//! published sources of the audited releases, which live in the drop-in
//! authority's `AUDITED_LOGGING_VERSIONS` and `AUDITED_VALUE_MACRO_VERSIONS`:
//! - `tracing::info!(..)` and `log::warn!(..)` (and the other leveled
//!   macros) build an event, from `src/macros.rs` of tracing and log;
//! - `anyhow::anyhow!(..)` builds an `anyhow::Error`, from anyhow's
//!   `src/macros.rs` (`bail!` and `ensure!` return, so they are not audited);
//! - `serde_json::json!(..)` builds a `serde_json::Value` through
//!   `json_internal!`, from serde_json's `src/macros.rs`.
//!
//! Such a path is trusted only when its root is that crate. That needs three
//! things:
//! - the drop-in manifest authority verifies the caller's file: a plain
//!   registry dependency, locked at an audited version;
//! - the caller's file has no `use` that binds the root name to anything
//!   else, no module of that name, no item-position macro call that could
//!   emit one, and no glob import that could bring one in, and no indexed
//!   file renames a crate to that name (`extern crate self as tracing;` at a
//!   crate root reaches every file of the crate);
//! - the macro's arguments do not mention the callee. A logging macro
//!   evaluates its arguments only when its level is enabled, so a call in
//!   them may not run, and in any audited macro a call there is not the
//!   call whose result the wrapper forwards.
//!
//! Anything else keeps the path opaque, as before.

use ra_ap_syntax::{AstNode, SyntaxKind, ast, ast::HasName};

use crate::analysis::facts::{FunctionSummary, RustIndex};

/// The leveled macros tracing and log each export under these names.
pub(super) use crate::analysis::syntax::LEVELED_LOGGING_MACROS;

/// The crate roots with audited macros, and the macros audited under each.
pub(super) const AUDITED_MACRO_ROOTS: &[(&str, &[&str])] = &[
    ("tracing", LEVELED_LOGGING_MACROS),
    ("log", LEVELED_LOGGING_MACROS),
    ("anyhow", &["anyhow"]),
    ("serde_json", &["json"]),
];

/// The [`AUDITED_MACRO_ROOTS`] that `caller` spells as the root of one of
/// its audited macros and that name the registry crate in its file. A root
/// spelled only for a type or function (`anyhow::Result`,
/// `serde_json::Value`) is skipped, so a caller with no audited macro path
/// reads no manifest and parses nothing. The cached manifest verdict runs
/// before the file parse and the workspace alias scan.
pub(super) fn verified_macro_roots(
    caller: &FunctionSummary,
    index: &RustIndex,
) -> Vec<&'static str> {
    let body: &str = &caller.body;
    let candidates: Vec<&'static str> = AUDITED_MACRO_ROOTS
        .iter()
        .filter(|(root, macros)| {
            macros
                .iter()
                .any(|name| body.contains(&format!("{root}::{name}")))
        })
        .map(|(root, _)| *root)
        .filter(|root| index.drop_in_manifests.verified(&caller.file, root))
        .collect();
    if candidates.is_empty() {
        return candidates;
    }
    let Some(file) = index.files().get(&caller.file) else {
        return Vec::new();
    };
    let source = file.source.clone();
    // A file past the nesting budget keeps its text in the index; parsing it
    // here overflowed the worker stack (#17514). Unscanned, it trusts no root.
    if crate::analysis::syntax::rust_nesting_refusal(&source).is_some() {
        return Vec::new();
    }
    let parsed = ast::SourceFile::parse(&source, ra_ap_syntax::Edition::CURRENT).tree();
    candidates
        .into_iter()
        .filter(|root| {
            !root_may_be_rebound(parsed.syntax(), root) && !extern_crate_alias_anywhere(index, root)
        })
        .collect()
}

/// Whether any indexed file renames a crate to `root` with `extern crate ..
/// as root;`. At a crate root such a rename (`extern crate self as tracing;`)
/// enters the extern prelude, so `tracing::` names it in every file of that
/// crate, not only the one that declares it. The scan does not work out
/// which crate a file belongs to: any such rename in the workspace refuses,
/// and so does a file past the nesting budget that ripr does not parse.
///
/// The answer is one reading of the whole index for a root, so the index
/// keeps it (#23783): every helper chain through a caller that spells an
/// audited macro asked again, and each time parsed every file that spells
/// both `extern` and the root.
fn extern_crate_alias_anywhere(index: &RustIndex, root: &str) -> bool {
    index
        .call_identity_memos
        .workspace_import_fact(&format!("extern-crate-alias:{root}"), || {
            scan_for_extern_crate_alias(index, root)
        })
}

fn scan_for_extern_crate_alias(index: &RustIndex, root: &str) -> bool {
    #[cfg(test)]
    ALIAS_SCANS.with(|scans| scans.set(scans.get() + 1));
    index.files().values().any(|file| {
        let source = &file.source;
        source.contains("extern") && source.contains(root) && {
            // A file past the nesting budget is not parsed (it overflowed the
            // worker stack, #17514), so it may hold the rename and refuses.
            if crate::analysis::syntax::rust_nesting_refusal(source).is_some() {
                return true;
            }
            let parsed = ast::SourceFile::parse(source, ra_ap_syntax::Edition::CURRENT).tree();
            parsed
                .syntax()
                .descendants()
                .filter_map(ast::ExternCrate::cast)
                .any(|krate| {
                    krate
                        .rename()
                        .and_then(|rename| rename.name())
                        .is_some_and(|name| name.text().trim_start_matches("r#") == root)
                })
        }
    })
}

#[cfg(test)]
thread_local! {
    /// Whole-index alias scans run on this thread.
    pub(super) static ALIAS_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether `root::` in `file` may name something other than the extern
/// crate `root`. Any binding anywhere in the file refuses, without resolving
/// which module it sits in.
fn root_may_be_rebound(file: &ra_ap_syntax::SyntaxNode, root: &str) -> bool {
    let names = |name: Option<ast::Name>| {
        name.is_some_and(|name| name.text().trim_start_matches("r#") == root)
    };
    crate::analysis::syntax::use_rebinds_crate_name(file, root)
        || file.descendants().any(|node| {
            if let Some(module) = ast::Module::cast(node.clone()) {
                return names(module.name());
            }
            if let Some(krate) = ast::ExternCrate::cast(node.clone()) {
                return names(krate.rename().and_then(|rename| rename.name()));
            }
            if let Some(tree) = ast::UseTree::cast(node.clone()) {
                return tree.star_token().is_some() && !glob_reads_in_file_module(&tree);
            }
            ast::MacroCall::can_cast(node.kind())
                && node.parent().is_some_and(|parent| {
                    matches!(
                        parent.kind(),
                        SyntaxKind::SOURCE_FILE | SyntaxKind::ITEM_LIST
                    )
                })
        })
}

/// `use self::*;`, or `use super::*;` inside an inline module: a glob whose
/// source module is in this file, so any binding it brings in is one the
/// whole-file scan already reads. Any other glob shape, including one nested
/// in a use list, may bring a binding of the root from elsewhere.
fn glob_reads_in_file_module(tree: &ast::UseTree) -> bool {
    let Some(path) = tree.path() else {
        return false;
    };
    if !tree
        .syntax()
        .parent()
        .is_some_and(|parent| ast::Use::can_cast(parent.kind()))
    {
        return false;
    }
    match path.syntax().text().to_string().as_str() {
        "self" => true,
        "super" => tree
            .syntax()
            .ancestors()
            .filter_map(ast::Module::cast)
            .any(|module| module.item_list().is_some()),
        _ => false,
    }
}

/// Whether the path `segments` (with no leading `::`) is an audited macro
/// under one of `verified_roots`. Spelling is exact: a raw identifier or any
/// leaf not audited under that root stays opaque.
pub(super) fn is_verified_audited_macro(segments: &[&str], verified_roots: &[&str]) -> bool {
    let [root, name] = segments else {
        return false;
    };
    verified_roots.contains(root)
        && AUDITED_MACRO_ROOTS
            .iter()
            .any(|(audited, macros)| audited == root && macros.contains(name))
}

/// Whether the delimited arguments that open at `open` in `masked` mention
/// `callee` as a whole word. An unbalanced argument list counts as a mention.
pub(super) fn arguments_mention(masked: &str, open: usize, callee: &str) -> bool {
    let Some(arguments) = delimited(masked, open) else {
        return true;
    };
    let is_ident = |c: char| crate::analysis::is_name_letter(c) || c == '_';
    arguments.match_indices(callee).any(|(at, _)| {
        let before = arguments[..at].chars().next_back();
        let after = arguments[at + callee.len()..].chars().next();
        !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
    })
}

/// The text between the delimiter at `open` and its matching close.
fn delimited(masked: &str, open: usize) -> Option<&str> {
    let bytes = masked.as_bytes();
    let (opener, closer) = match bytes.get(open)? {
        b'(' => (b'(', b')'),
        b'[' => (b'[', b']'),
        b'{' => (b'{', b'}'),
        _ => return None,
    };
    let mut depth = 0usize;
    for (at, byte) in bytes.iter().enumerate().skip(open) {
        if *byte == opener {
            depth += 1;
        } else if *byte == closer {
            depth -= 1;
            if depth == 0 {
                return masked.get(open + 1..at);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests;

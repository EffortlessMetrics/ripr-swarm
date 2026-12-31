//! #23334: a file of `tests/`, `benches/` or `examples/` that loads one from
//! outside these folders, `#[path = "../src/fixtures.rs"] mod fixtures;`.
//!
//! Cargo compiles the loaded file into the test's crate too. That moves no
//! module of the library, so only a function of the loaded file has two module
//! paths, as long as the file leads to no other one and names nothing by a path
//! that means something else in the crate of the test.

use super::super::related_tests::normalize_path;
use super::{RustIndex, package_key_in, path_attribute_modules, path_value_stays};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxToken, ast};
use std::path::Path;

/// The files outside the folders of the test file `file` that it loads, or
/// `None` when one of its `#[path]`s cannot be read, names a file ripr did not
/// index, one of another package or a target of its own, or loads a file that
/// is not [`self_contained`].
pub(super) fn outside_loads(
    index: &RustIndex,
    file: &Path,
    source: &str,
    folders: &[String],
) -> Option<Vec<String>> {
    let package = package_key_in(index, file);
    let mut loads = Vec::new();
    for (module, value) in path_attribute_modules(source)? {
        if path_value_stays(&value, folders) {
            continue;
        }
        // Inside `mod a { .. }` the path starts from another directory.
        let top_level = module
            .syntax()
            .parent()
            .is_some_and(|parent| parent.kind() == SyntaxKind::SOURCE_FILE);
        if !top_level || module.item_list().is_some() {
            return None;
        }
        let target = resolved(file, &value)?;
        let (path, facts) = index
            .files()
            .iter()
            .find(|(path, _)| normalize_path(path) == target)?;
        let source = &facts.data().source;
        if package_key_in(index, path) != package
            || !self_contained(source)
            // A target of its own, or tests outside `src/`: whether Cargo runs
            // them is a question about the crates that load the file.
            || index.member_crates.is_declared_target_entry(path)
            || (!below_src(path) && may_hold_tests(source))
        {
            return None;
        }
        loads.push(target);
    }
    Some(loads)
}

fn below_src(file: &Path) -> bool {
    file.components().any(|part| part.as_os_str() == "src")
}

/// Whether an attribute of `source` names a test.
fn may_hold_tests(source: &str) -> bool {
    crate::analysis::syntax::parse_clean_source_file(source).is_none_or(|parse| {
        parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Attr::cast)
            .any(|attribute| attribute.syntax().text().to_string().contains("test"))
    })
}

/// The normalized path that the relative `value` names from beside `file`.
fn resolved(file: &Path, value: &str) -> Option<String> {
    if value.is_empty() || value.starts_with('/') || value.contains(['\\', ':']) {
        return None;
    }
    let file = normalize_path(file);
    let mut parts: Vec<&str> = file.split('/').collect();
    parts.pop();
    for part in value.split('/') {
        match part {
            "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Whether `source` means the same in every crate that compiles it: it loads
/// no other file, and names nothing above itself through `crate` or `super`.
fn self_contained(source: &str) -> bool {
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return false;
    };
    let file = parse.tree();
    let modules_have_bodies = file
        .syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .all(|module| module.item_list().is_some());
    modules_have_bodies
        && file
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .all(|token| {
                let within = |kind: SyntaxKind| {
                    token
                        .parent_ancestors()
                        .any(|ancestor| ancestor.kind() == kind)
                };
                match token.kind() {
                    // `pub(crate)` names no item.
                    SyntaxKind::CRATE_KW => within(SyntaxKind::VISIBILITY),
                    SyntaxKind::SUPER_KW => {
                        within(SyntaxKind::VISIBILITY)
                            || within(SyntaxKind::MODULE)
                                && !within(SyntaxKind::USE_TREE_LIST)
                                && !follows_super(&token)
                    }
                    SyntaxKind::MOD_KW => !within(SyntaxKind::TOKEN_TREE),
                    SyntaxKind::IDENT => token.text().trim_start_matches("r#") != "include",
                    _ => true,
                }
            })
}

/// Whether `token` is the second `super` of `super::super`, which leaves a
/// module inside the file.
fn follows_super(token: &SyntaxToken) -> bool {
    std::iter::successors(token.prev_token(), SyntaxToken::prev_token)
        .find(|before| {
            let gap = [SyntaxKind::WHITESPACE, SyntaxKind::COMMENT].contains(&before.kind());
            !gap && !matches!(before.text(), ":" | "::")
        })
        .is_some_and(|before| before.kind() == SyntaxKind::SUPER_KW)
}

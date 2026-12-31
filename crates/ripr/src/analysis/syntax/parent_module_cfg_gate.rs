//! Whether an owner file sits behind a `#[cfg]` on a parent `mod` declaration (#5616).
//!
//! `ripr agent stub` already refuses when the owner's own file gates the function
//! or an enclosing inline module. A gate on the out-of-line `mod child;` in a
//! parent file is invisible from the child file's AST, so this walks the default
//! module-declaration chain upward and reads only the declaring files along it.

use super::module_tree::enclosing_inline_modules;
use super::parse_clean_source_file;
use crate::analysis::facts::cfg_predicates::attribute_test_build_availability;
use crate::analysis::facts::member_crates::MemberCrates;
use crate::analysis::facts::{rust_source_text, test_gate_is_default_enabled};
use crate::analysis::workspace::module_parent_candidates;
use ra_ap_syntax::AstNode;
use ra_ap_syntax::ast::{self, HasName};
use std::cell::OnceCell;
use std::path::{Path, PathBuf};

/// `true` when every parent `mod` declaration that default-resolves to the owner
/// file carries only cfgs a plain `cargo test` build may not enable. A gate the
/// package's default features switch on is open there (`similar` keeps its
/// `merge` module behind the default feature `text`).
pub(crate) fn owner_gated_by_parent_mod_declarations(
    package_root: &Path,
    owner_file: &Path,
) -> bool {
    let mut current = owner_file
        .strip_prefix("./")
        .unwrap_or(owner_file)
        .to_path_buf();
    current = PathBuf::from(current.to_string_lossy().replace('\\', "/"));
    let package = OnceCell::new();
    let is_open = |attribute: &str| {
        attribute_test_build_availability(attribute) == Some(true)
            || test_gate_is_default_enabled(
                attribute,
                package
                    .get_or_init(|| {
                        MemberCrates::new(package_root).default_test_features(owner_file)
                    })
                    .as_ref(),
            )
    };
    while let Some(child_name) = out_of_line_module_name(&current) {
        let candidates = declaring_file_candidates(&current);
        if candidates.is_empty() {
            break;
        }
        let mut declared_in = None;
        for candidate in candidates {
            let path = package_root.join(&candidate);
            // Read as the index does (#14230): a BOM-prefixed declaring file
            // otherwise fails the clean parse and its `#[cfg]` gate is missed.
            let Ok(bytes) = crate::analysis::committed_source::read_bytes_at(&path) else {
                continue;
            };
            let source = rust_source_text(&bytes);
            if source.not_utf8 {
                continue;
            }
            let source = source.text;
            let modules = find_declaring_modules(&source, &child_name, &candidate, &current);
            if modules.is_empty() {
                continue;
            }
            if modules.iter().all(|module| is_gated(module, &is_open)) {
                return true;
            }
            declared_in = Some(candidate);
            break;
        }
        let Some(parent) = declared_in else {
            break;
        };
        if parent
            .file_name()
            .is_some_and(|name| matches!(name.to_str(), Some("lib.rs" | "main.rs")))
        {
            break;
        }
        current = parent;
    }
    false
}

fn declaring_file_candidates(current: &Path) -> Vec<PathBuf> {
    let mut candidates = module_parent_candidates(current);
    for root in ["src/lib.rs", "src/main.rs"] {
        let path = PathBuf::from(root);
        if !candidates.contains(&path) {
            candidates.push(path);
        }
    }
    candidates
}

fn out_of_line_module_name(file: &Path) -> Option<String> {
    let file_name = file.file_name()?.to_str()?;
    if file_name == "lib.rs" || file_name == "main.rs" {
        return None;
    }
    if file_name == "mod.rs" {
        return file
            .parent()?
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::to_string);
    }
    file.file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::to_string)
}

fn find_declaring_modules(
    source: &str,
    child_name: &str,
    declaring_file: &Path,
    child_file: &Path,
) -> Vec<ast::Module> {
    let Some(parse) = parse_clean_source_file(source) else {
        return Vec::new();
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .filter(|module| module.item_list().is_none())
        .filter(|module| {
            module
                .name()
                .is_some_and(|name| name.text().trim_start_matches("r#") == child_name)
        })
        .filter(|module| {
            enclosing_inline_modules(module).is_some_and(|inline| {
                default_resolution_matches(declaring_file, &inline, child_name, child_file)
            })
        })
        .collect()
}

fn default_resolution_matches(
    declaring_file: &Path,
    inline: &[String],
    name: &str,
    child_file: &Path,
) -> bool {
    let dir = module_directory_for(declaring_file, inline);
    let rs = dir.join(format!("{name}.rs"));
    let mod_rs = dir.join(name).join("mod.rs");
    child_file == rs || child_file == mod_rs
}

fn module_directory_for(declaring_file: &Path, inline: &[String]) -> PathBuf {
    let declaring = PathBuf::from(declaring_file.to_string_lossy().replace('\\', "/"));
    let parent = declaring
        .parent()
        .filter(|directory| !directory.as_os_str().is_empty())
        .unwrap_or(Path::new(""));
    let file_name = declaring
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let mut directory = if file_name == "mod.rs" || file_name == "lib.rs" || file_name == "main.rs"
    {
        parent.to_path_buf()
    } else {
        parent.join(
            declaring
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default(),
        )
    };
    for segment in inline {
        directory.push(segment);
    }
    directory
}

fn is_gated(module: &ast::Module, is_open: &impl Fn(&str) -> bool) -> bool {
    module.syntax().ancestors().any(|node| {
        node.children()
            .filter_map(ast::Attr::cast)
            .any(|attr| !is_open(&attr.syntax().text().to_string()))
    })
}

#[cfg(test)]
mod tests;

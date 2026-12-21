//! Fail-closed guards for spelled `path::Type::name(..)` inherent owner
//! calls (#19954), reusing the alias-form gates from #19762 (#19634).

use super::{
    CrateLayout, anchored_rest, declaration_chain_reaches_file_for_caller,
    declaration_chain_reaches_file_from_root, has_path_attribute, is_plain_integration_test,
    module_path_of, own_crate_names_of, package_key_in, package_remaps_owner_module_paths,
    source_may_splice_items, under_tests_dir,
};
use crate::analysis::facts::{FunctionContainer, FunctionImplContext, FunctionSummary};
use crate::analysis::rust_index::{RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasAttrs, HasName, HasVisibility},
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Whether a type-path call of an inherent associated function may credit the
/// owner. Method-call syntax and free functions are unchanged.
pub(in crate::analysis) fn inherent_spelled_path_admits_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    qualifier: &Option<Vec<String>>,
    is_method: bool,
) -> bool {
    if is_method {
        return true;
    }
    let FunctionContainer::Inherent { self_ty: _ } = &owner.item.container else {
        return true;
    };
    if owner.item.has_self_param {
        return true;
    }
    let Some(segments) = qualifier else {
        return true;
    };
    // Only `path::Type::name(..)` with at least one module segment; bare
    // `Type::name(..)` keeps the prior settlement for same-crate unit tests.
    if segments.len() < 2 {
        return true;
    }
    let Some(path_type) = segments.last().map(String::as_str) else {
        return true;
    };
    let FunctionImplContext::Impl { self_type } = &owner.impl_context else {
        return false;
    };
    let head = type_head(self_type);
    if head.contains("::") {
        return false;
    }
    let strict = spelled_path_strict_external_caller(index, owner, test);
    if strict {
        if !owner_impl_is_admissible(index, owner) {
            return false;
        }
    } else if !owner_impl_is_admissible_for_same_crate_caller(index, owner, test) {
        return false;
    }
    let Some(facts) = index.files().get(&test.file) else {
        return false;
    };
    let test_source: &str = &facts.source;
    if source_may_splice_items(test_source, true)
        || has_path_attribute(test_source)
        || package_remaps_owner_module_paths(index, owner)
    {
        return false;
    }
    let module = &segments[..segments.len() - 1];
    let Some(owner_module) = module_path_of(owner, true) else {
        return false;
    };
    let Some(rest) = anchored_rest(index, owner, test, module) else {
        return false;
    };
    if rest != owner_module
        && !type_alias_in_module_targets_owner(index, test_source, owner, path_type, rest)
    {
        return false;
    }
    if path_root_may_name_foreign_crate(index, owner, test, test_source, module) {
        return false;
    }
    if path_type != head && spelled_type_alias_misleads_owner(index, test_source, owner, path_type)
    {
        return false;
    }
    true
}

/// Integration tests, doctests, and other crates; not `#[cfg(test)]` modules in
/// the owner's package `src/`.
fn spelled_path_strict_external_caller(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    if is_plain_integration_test(index, test) || index.doctest_source(test).is_some() {
        return true;
    }
    if under_tests_dir(&test.file) {
        return true;
    }
    package_key_in(index, &test.file) != package_key_in(index, &owner.file)
}

fn type_head(self_type: &str) -> &str {
    self_type
        .split_once('<')
        .map_or(self_type, |(head, _)| head)
}

fn owner_impl_is_admissible(index: &RustIndex, owner: &FunctionSummary) -> bool {
    crate::analysis::classify::transitive_reach::indexed_declaration(index, owner).is_some_and(
        |declaration| {
            declaration
                .visibility()
                .is_some_and(|visibility| visibility.syntax().text() == "pub")
                && owner_impl_is_ungated_module_item(&declaration)
        },
    ) && owner_module_chain_is_ungated(index, &owner.file)
}

/// Same-crate caller variant (#19954 review): a `#[cfg(test)]` unit test in
/// a sibling module is not an external caller, but it also cannot see a
/// private inherent fn in that sibling, and a `#[cfg(not(test))]` (or other
/// non-test) impl is not compiled for it. Admit only when the fn's
/// visibility reaches the caller's module and every `cfg` on the fn, its
/// impl and enclosing modules is established for the caller's build
/// (`cfg(test)` for a unit-test caller, non-test otherwise). Unknown
/// callers, visibilities and cfg predicates fail closed.
fn owner_impl_is_admissible_for_same_crate_caller(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    let Some(caller) = caller_context(index, test) else {
        return false;
    };
    let Some(owner_module) = module_path_of(owner, true) else {
        return false;
    };
    let same_crate = {
        let owner_package = package_key_in(index, &owner.file);
        let layout = CrateLayout::new(index, owner_package.as_deref());
        package_key_in(index, &test.file) == owner_package
            && layout.class(index, &test.file).is_some()
            && layout.class(index, &test.file) == layout.class(index, &owner.file)
    };
    crate::analysis::classify::transitive_reach::indexed_declaration(index, owner).is_some_and(
        |declaration| {
            visibility_admits(
                declaration.visibility(),
                &owner_module,
                &caller.module,
                same_crate,
            ) && owner_impl_cfg_is_admissible(&declaration, caller.in_test_build)
        },
    ) && owner_module_chain_is_available(index, &owner.file, caller.in_test_build)
}

fn visibility_admits(
    visibility: Option<ast::Visibility>,
    owner_module: &[String],
    caller_module: &[String],
    same_crate: bool,
) -> bool {
    let descendant_or_equal =
        |base: &[String]| caller_module.len() >= base.len() && caller_module[..base.len()] == *base;
    let Some(visibility) = visibility else {
        return descendant_or_equal(owner_module);
    };
    let text: String = visibility
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    match text.as_str() {
        "pub" => true,
        "pub(crate)" => same_crate,
        "pub(self)" => descendant_or_equal(owner_module),
        "pub(super)" => descendant_or_equal(&owner_module[..owner_module.len().saturating_sub(1)]),
        _ => {
            let Some(path) = text
                .strip_prefix("pub(in")
                .and_then(|rest| rest.strip_suffix(')'))
            else {
                return false;
            };
            let mut resolved: Vec<String> = Vec::new();
            for (at, segment) in path.split("::").filter(|s| !s.is_empty()).enumerate() {
                let segment = segment.trim_start_matches("r#");
                match (at, segment) {
                    (0, "crate") => {}
                    (0, "self") => resolved = owner_module.to_vec(),
                    (0, "super") => {
                        resolved = owner_module[..owner_module.len().saturating_sub(1)].to_vec();
                    }
                    (_, "super") => {
                        resolved.pop();
                    }
                    (_, "self") => {}
                    (_, name) => resolved.push(name.to_string()),
                }
            }
            descendant_or_equal(&resolved)
        }
    }
}

fn owner_impl_cfg_is_admissible(declaration: &ast::Fn, in_test_build: bool) -> bool {
    fn admissible(item: &dyn HasAttrs, in_test_build: bool) -> bool {
        ast::attrs_including_inner(item).all(|attr| {
            crate::analysis::facts::cfg_predicates::attribute_build_availability(
                &attr.syntax().text().to_string(),
                in_test_build,
            ) == Some(true)
        })
    }
    if !admissible(declaration, in_test_build) {
        return false;
    }
    let Some(impl_item) = declaration
        .syntax()
        .parent()
        .filter(|parent| ast::AssocItemList::can_cast(parent.kind()))
        .and_then(|list| list.parent())
        .and_then(ast::Impl::cast)
    else {
        return false;
    };
    if impl_item
        .self_ty()
        .is_some_and(|ty| ty.syntax().text().to_string().contains("::"))
    {
        return false;
    }
    if !admissible(&impl_item, in_test_build) {
        return false;
    }
    let mut parent = impl_item.syntax().parent();
    loop {
        let Some(node) = parent else {
            return false;
        };
        if let Some(file) = ast::SourceFile::cast(node.clone()) {
            return admissible(&file, in_test_build);
        }
        let Some(module) = ast::ItemList::cast(node)
            .and_then(|list| list.syntax().parent())
            .and_then(ast::Module::cast)
        else {
            return false;
        };
        if !admissible(&module, in_test_build) {
            return false;
        }
        parent = module.syntax().parent();
    }
}

struct CallerContext {
    module: Vec<String>,
    in_test_build: bool,
}

fn caller_context(index: &RustIndex, test: &TestSummary) -> Option<CallerContext> {
    let facts = index.files().get(&test.file)?;
    let parse = parse_clean_source_file(&facts.source)?;
    let tree = parse.tree();
    let line_of = |offset: ra_ap_syntax::TextSize| {
        facts
            .source
            .get(..usize::from(offset))
            .map(|before| 1 + before.bytes().filter(|byte| *byte == b'\n').count())
    };
    let test_name = test.name.trim_start_matches("r#");
    let mut found = tree
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function
                .name()
                .is_some_and(|name| name.text().trim_start_matches("r#") == test_name)
                && function.fn_token().is_some_and(|token| {
                    line_of(token.text_range().start()) == Some(test.start_line)
                })
        });
    let (Some(caller_fn), None) = (found.next(), found.next()) else {
        return None;
    };
    let mut inline: Vec<String> = Vec::new();
    let mut in_test_build = caller_fn.attrs().any(|attr| {
        attr.path()
            .and_then(|path| path.segment())
            .is_some_and(|segment| {
                segment.syntax().text().to_string().trim_start_matches("r#") == "test"
            })
            || crate::analysis::facts::cfg_predicates::attribute_is_plain_test_gate(
                &attr.syntax().text().to_string(),
            )
    }) || test
        .attrs
        .iter()
        .any(|attr| attr.trim().trim_start_matches('#').contains("test"));
    for ancestor in caller_fn.syntax().ancestors().skip(1) {
        if ast::BlockExpr::can_cast(ancestor.kind()) || ast::Fn::can_cast(ancestor.kind()) {
            return None;
        }
        if let Some(file) = ast::SourceFile::cast(ancestor.clone())
            && file.attrs().any(|attr| {
                crate::analysis::facts::cfg_predicates::attribute_is_plain_test_gate(
                    &attr.syntax().text().to_string(),
                )
            })
        {
            in_test_build = true;
        }
        if let Some(module) = ast::Module::cast(ancestor) {
            if module.attrs().any(|attr| {
                crate::analysis::facts::cfg_predicates::attribute_is_plain_test_gate(
                    &attr.syntax().text().to_string(),
                )
            }) {
                in_test_build = true;
            }
            let name = module.name()?;
            let text = name.text();
            inline.push(text.strip_prefix("r#").unwrap_or(text).to_string());
        }
    }
    inline.reverse();
    let mut module = super::file_module_segments(&test.file)?;
    module.extend(inline);
    Some(CallerContext {
        module,
        in_test_build,
    })
}

/// The crate root `file` composes under, or `src/lib.rs` when composition
/// is not established (the reading the chain walk had before #19954 review).
fn owner_crate_root(index: &RustIndex, file: &Path) -> PathBuf {
    crate::analysis::classify::owner_pin::target_root(file, index, &BTreeSet::new())
        .unwrap_or_else(|| PathBuf::from("src/lib.rs"))
}

fn owner_chain_refused(index: &RustIndex, file: &Path) -> bool {
    super::mounted_flat_bin(index, file).is_some()
        || !matches!(
            super::custom_lib_root_reading(index, file),
            super::CustomRootReading::NotBelowRoot
        )
}

fn owner_module_chain_is_ungated(index: &RustIndex, file: &Path) -> bool {
    *index
        .call_identity_memos
        .owner_module_chains
        .get_or_build(&file.to_path_buf(), || {
            if owner_chain_refused(index, file) {
                false
            } else {
                declaration_chain_reaches_file_from_root(
                    index,
                    file,
                    &owner_crate_root(index, file),
                )
            }
        })
}

/// The chain reading for a same-crate caller: a `cfg` on an out-of-line
/// module declaration that is established for the caller's build (for
/// example `#[cfg(all())]`) does not gate the chain for it, so the answer is
/// keyed by that build. Unknown or known-off predicates still refuse.
fn owner_module_chain_is_available(index: &RustIndex, file: &Path, in_test_build: bool) -> bool {
    *index
        .call_identity_memos
        .owner_module_chains_for_build
        .get_or_build(&(file.to_path_buf(), in_test_build), || {
            if owner_chain_refused(index, file) {
                false
            } else {
                declaration_chain_reaches_file_for_caller(
                    index,
                    file,
                    &owner_crate_root(index, file),
                    in_test_build,
                )
            }
        })
}

/// Whether a `cfg_attr` introduces a `cfg` attribute, the one way it can
/// gate an item's existence (verified: `#[cfg_attr(all(), cfg(any()))]`
/// strips the item). The scan reads the introduced list after the first
/// top-level comma; a `cfg(` inside a string there reads as gating, which
/// only withholds, never credits.
fn cfg_attr_introduces_cfg(attr_text: &str) -> bool {
    let Some(rest) = attr_text.split("cfg_attr").nth(1) else {
        return true;
    };
    let mut depth = 0i32;
    let mut after_condition = false;
    let mut word = String::new();
    for ch in rest.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 1 => after_condition = true,
            _ => {}
        }
        if ch.is_alphanumeric() || ch == '_' {
            word.push(ch);
        } else {
            if after_condition && depth >= 1 && word == "cfg" && ch == '(' {
                return true;
            }
            word.clear();
        }
    }
    false
}

fn owner_impl_is_ungated_module_item(declaration: &ast::Fn) -> bool {
    // Only a `cfg` gates an item's existence. A `cfg_attr` that merely
    // applies other attributes (the common `#![cfg_attr(docsrs,
    // feature(doc_cfg))]` in `lib.rs`) does not; one that introduces a
    // `cfg` does, and an attribute this reader cannot classify fails
    // closed.
    fn ungated(item: &dyn HasAttrs) -> bool {
        ast::attrs_including_inner(item).all(|attr| match attr.meta() {
            Some(ast::Meta::CfgMeta(_)) => false,
            Some(ast::Meta::CfgAttrMeta(_)) => {
                !cfg_attr_introduces_cfg(&attr.syntax().text().to_string())
            }
            Some(_) => true,
            None => false,
        })
    }
    if !ungated(declaration) {
        return false;
    }
    let Some(impl_item) = declaration
        .syntax()
        .parent()
        .filter(|parent| ast::AssocItemList::can_cast(parent.kind()))
        .and_then(|list| list.parent())
        .and_then(ast::Impl::cast)
    else {
        return false;
    };
    if impl_item
        .self_ty()
        .is_some_and(|ty| ty.syntax().text().to_string().contains("::"))
    {
        return false;
    }
    if !ungated(&impl_item) {
        return false;
    }
    let mut parent = impl_item.syntax().parent();
    loop {
        let Some(node) = parent else {
            return false;
        };
        if let Some(file) = ast::SourceFile::cast(node.clone()) {
            return ungated(&file);
        }
        let Some(module) = ast::ItemList::cast(node)
            .and_then(|list| list.syntax().parent())
            .and_then(ast::Module::cast)
        else {
            return false;
        };
        if !ungated(&module) {
            return false;
        }
        parent = module.syntax().parent();
    }
}

fn path_root_may_name_foreign_crate(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    test_source: &str,
    module: &[String],
) -> bool {
    let Some(first) = module.first() else {
        return false;
    };
    if matches!(first.as_str(), "crate" | "self" | "super") {
        return index.doctest_source(test).is_some() && first == "crate";
    }
    if super::mentions_word(test_source, &format!("mod {first}"))
        || extern_crate_binds_segment(test_source, first)
    {
        return true;
    }
    let owner_package = package_key_in(index, &owner.file);
    let layout = CrateLayout::new(index, owner_package.as_deref());
    let names = own_crate_names_of(
        &owner.file,
        owner_package.as_deref(),
        layout.class(index, &owner.file).as_deref(),
        test,
        index,
    );
    !names.contains(first)
}

fn extern_crate_binds_segment(source: &str, alias: &str) -> bool {
    let Some(parse) = parse_clean_source_file(source) else {
        return true;
    };
    parse.tree().syntax().descendants().any(|node| {
        ast::ExternCrate::cast(node).is_some_and(|item| {
            // Only a rename rebinds the segment to a different crate. An
            // unrenamed `extern crate demo;` names that crate itself, which
            // the own-crate-names check below judges; `extern crate other
            // as demo;` is the foreign rebinding this guard exists for.
            item.rename()
                .and_then(|rename| rename.name().map(|name| name.text().to_string()))
                .as_deref()
                == Some(alias)
        })
    })
}

/// The call's type segment names a `type` alias whose target is not the
/// owner's impl type (shape D: `n::C::check` runs `Real::check` while the
/// diff sits on `Shadow::check` in the same module).
fn spelled_type_alias_misleads_owner(
    index: &RustIndex,
    test_source: &str,
    owner: &FunctionSummary,
    path_type: &str,
) -> bool {
    let FunctionImplContext::Impl {
        self_type: owner_ty,
    } = &owner.impl_context
    else {
        return true;
    };
    let owner_head = type_head(owner_ty);
    let mut alias_target = type_alias_target_in_sources(test_source, path_type);
    if alias_target.is_none()
        && let Some(facts) = index.files().get(&owner.file)
    {
        alias_target = type_alias_target_in_sources(&facts.source, path_type);
    }
    let Some(alias_target) = alias_target else {
        return false;
    };
    owner_head != alias_target.as_str()
}

fn type_alias_target_in_sources(source: &str, alias_name: &str) -> Option<String> {
    let parse = parse_clean_source_file(source)?;
    for node in parse.tree().syntax().descendants() {
        let Some(alias) = ast::TypeAlias::cast(node) else {
            continue;
        };
        let Some(name) = alias.name() else {
            continue;
        };
        if name.text().trim_start_matches("r#") != alias_name {
            continue;
        }
        let Some(ty) = alias.ty() else {
            continue;
        };
        return Some(type_path_tail(&ty.syntax().text().to_string()));
    }
    None
}

/// A spelled `rest::Type::fn` reaches the owner when `Type` is a `type`
/// alias in `rest` for the owner's impl type.
fn type_alias_in_module_targets_owner(
    index: &RustIndex,
    test_source: &str,
    owner: &FunctionSummary,
    path_type: &str,
    rest: &[String],
) -> bool {
    let FunctionImplContext::Impl {
        self_type: owner_ty,
    } = &owner.impl_context
    else {
        return false;
    };
    let owner_head = type_head(owner_ty);
    let Some(module) = rest.last() else {
        return false;
    };
    let from_owner = index
        .files()
        .get(&owner.file)
        .and_then(|facts| type_alias_in_module(&facts.source, module, path_type));
    let Some(target) = type_alias_in_module(test_source, module, path_type).or(from_owner) else {
        return false;
    };
    target == owner_head
}

fn type_alias_in_module(source: &str, module: &str, alias_name: &str) -> Option<String> {
    let parse = parse_clean_source_file(source)?;
    for node in parse.tree().syntax().descendants() {
        let Some(alias) = ast::TypeAlias::cast(node) else {
            continue;
        };
        let Some(name) = alias.name() else {
            continue;
        };
        let name = name.text().to_string().trim_start_matches("r#").to_string();
        if name != alias_name {
            continue;
        }
        if type_alias_enclosing_module(&alias).is_none_or(|enclosing| enclosing != module) {
            continue;
        }
        let Some(ty) = alias.ty() else {
            continue;
        };
        return Some(type_path_tail(&ty.syntax().text().to_string()));
    }
    None
}

fn type_alias_enclosing_module(alias: &ast::TypeAlias) -> Option<String> {
    let mut cursor = alias.syntax().parent();
    while let Some(node) = cursor {
        if let Some(module) = ast::Module::cast(node.clone()) {
            return module
                .name()
                .map(|name| name.text().trim_start_matches("r#").to_string());
        }
        cursor = node.parent();
    }
    None
}

fn type_path_tail(ty_text: &str) -> String {
    // Strip generic arguments first, the way `type_head` strips them from
    // the owner's impl type: `crate::Real<u32>` and
    // `Foo<std::vec::Vec<u8>>` name `Real` and `Foo`, not `Real<u32>` or
    // the garbage a `::` split inside the arguments would leave.
    let mut head = String::with_capacity(ty_text.len());
    let mut depth = 0usize;
    for ch in ty_text.chars() {
        match ch {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => head.push(ch),
            _ => {}
        }
    }
    match head.rsplit("::").next() {
        Some(segment) => segment.trim().trim_start_matches("r#").to_string(),
        None => head.trim().to_string(),
    }
}

#[cfg(test)]
mod tests;

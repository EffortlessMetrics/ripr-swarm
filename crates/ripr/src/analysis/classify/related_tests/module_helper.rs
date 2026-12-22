//! A test's bare call of a helper that lives in a sibling module file of its
//! own integration-test crate (#5334).
//!
//! semver's `tests/test_version.rs` holds `mod util; use crate::util::*;` and
//! `tests/util/mod.rs` holds `pub(super) fn version(text: &str) -> Version {
//! Version::parse(text).unwrap() }`. The same-file helper credit lends only a
//! helper of the test's own file, and the bare-call entry rule refuses every
//! glob. This reading admits the one shape where the bare name can only mean
//! that helper, and it relates the test only; whether anything observes the
//! helper's result stays with the ordinary rules.
//!
//! Fail-closed admit, all of:
//!
//! - the test sits in a test-crate root `tests/<file>.rs` whose package
//!   compiles its files in place, and the helper is a top-level, visible,
//!   `cfg`-free `fn` of the one module file `tests/<m>.rs` or
//!   `tests/<m>/mod.rs` the root mounts;
//! - the root declares `mod <m>;` exactly once, out of line and without
//!   attributes, holds exactly one glob import in the whole file, that glob is
//!   `crate::<m>::*` (or `self::<m>::*`) at the file's top level beside the
//!   test, and no item or import of the file is named like the helper;
//! - the root splices no items and the helper's module file splices none, and
//!   neither file holds an `extern crate` item;
//! - the test calls the helper's name as a bare direct call that no local
//!   binding or import shadows.

use crate::analysis::facts::CallFact;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasAttrs, HasModuleItem, HasName, HasVisibility},
};

pub(super) fn test_calls_module_helper(
    test: &TestSummary,
    helper: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    use crate::analysis::classify::helper_transfer;
    module_helper_is_in_scope(test, helper, index)
        && direct_calls(test, helper).any(|call| {
            !helper_transfer::test_call_is_shadowed_for_entry(index, test, helper, call.line)
        })
}

/// The test's bare direct calls of the helper's name.
pub(super) fn direct_calls<'t>(
    test: &'t TestSummary,
    helper: &'t FunctionSummary,
) -> impl Iterator<Item = &'t CallFact> {
    use crate::analysis::classify::helper_transfer;
    test.calls.iter().filter(|call| {
        call.name == helper.name
            && (test.start_line..=test.end_line).contains(&call.line)
            && helper_transfer::is_direct_call_site(
                &crate::analysis::language::mask_rust_comments_and_strings(&call.text),
                &helper.name,
            )
    })
}

/// Every file-level link between a test and a helper of its sibling module:
/// all of [`test_calls_module_helper`] except the reading of the calls and of
/// local bindings, which the caller still owes.
pub(super) fn module_helper_is_in_scope(
    test: &TestSummary,
    helper: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    use crate::analysis::classify::call_identity;
    if !call_identity::is_plain_integration_test(index, test)
        || !call_identity::is_plain_integration_test_file(index, &helper.file)
        || helper.item.container != crate::analysis::facts::FunctionContainer::Free
        || helper.attrs.iter().any(|attr| attr.contains("cfg"))
    {
        return false;
    }
    let Some(module) = mounted_module_name(index, test, helper) else {
        return false;
    };
    let (Some(facts), Some(helper_facts)) = (
        index.files().get(&test.file),
        index.files().get(&helper.file),
    ) else {
        return false;
    };
    let source = &facts.source;
    let refused = !call_identity::file_attributes_preserve_items(index, &test.file)
        || !call_identity::file_attributes_preserve_items(index, &helper.file)
        || call_identity::source_may_splice_items(source, true)
        || call_identity::source_may_splice_items(&helper_facts.source, true)
        || declares_extern_crate(source)
        || declares_extern_crate(&helper_facts.source)
        || super::test_file_declares_item_named(source, &helper.name)
        || !super::glob_and_test_share_the_file_scope(source, &test.name)
        || !root_mounts_module_once(source, &module)
        || !only_glob_is_the_module(source, &module)
        || file_imports_name(source, &helper.name)
        || !helper_is_the_visible_top_level_fn(index, helper);
    !refused
}

/// Whether the file holds an `extern crate` item at any depth, or cannot be
/// read. `extern crate other as sv;` at the test-crate root rebinds the import
/// root for every module of that crate, so `use sv::Version;` in the helper's
/// file names another crate's type (#5334).
fn declares_extern_crate(source: &str) -> bool {
    let parse = ast::SourceFile::parse(source, ra_ap_syntax::Edition::CURRENT);
    !parse.errors().is_empty()
        || parse
            .tree()
            .syntax()
            .descendants()
            .any(|node| ast::ExternCrate::can_cast(node.kind()))
}

/// The module name `m` when the test file is `<dir>/tests/<file>.rs` and the
/// helper file is the one of `<dir>/tests/<m>.rs` and `<dir>/tests/<m>/mod.rs`
/// that exists.
fn mounted_module_name(
    index: &RustIndex,
    test: &TestSummary,
    helper: &FunctionSummary,
) -> Option<String> {
    let tests_dir = test.file.parent()?;
    if tests_dir.file_name()? != "tests" || test.file.extension()? != "rs" {
        return None;
    }
    // Read by path components, so the host separator does not matter.
    let relative = helper.file.strip_prefix(tests_dir).ok()?;
    let mut components = relative.components();
    let first = components.next()?.as_os_str().to_str()?;
    let (module, via_mod_rs) = match components.next() {
        Some(second) if second.as_os_str() == "mod.rs" && components.next().is_none() => {
            (first, true)
        }
        Some(_) => return None,
        None => (first.strip_suffix(".rs")?, false),
    };
    if module.is_empty() || !crate::analysis::classify::helper_transfer::is_identifier(module) {
        return None;
    }
    let twin = if via_mod_rs {
        tests_dir.join(format!("{module}.rs"))
    } else {
        tests_dir.join(module).join("mod.rs")
    };
    (index.files().get(&twin).is_none()).then(|| module.to_string())
}

/// The root declares `mod <module>;` exactly once at its top level, out of
/// line and with no attribute, and no other top-level module of that name.
fn root_mounts_module_once(source: &str, module: &str) -> bool {
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return false;
    };
    let mut named = parse.tree().items().filter_map(|item| match item {
        ast::Item::Module(item) => item
            .name()
            .is_some_and(|name| name.text().trim_start_matches("r#") == module)
            .then_some(item),
        _ => None,
    });
    let (Some(only), None) = (named.next(), named.next()) else {
        return false;
    };
    only.item_list().is_none() && only.attrs().next().is_none()
}

/// The whole file holds exactly one glob import and it is `crate::<module>::*`
/// or `self::<module>::*`, unaliased, with no attribute on its `use` item.
fn only_glob_is_the_module(source: &str, module: &str) -> bool {
    let globs: Vec<_> = super::super::reveal::flattened_use_paths(source)
        .into_iter()
        .filter(|import| import.path.ends_with('*'))
        .collect();
    let [only] = globs.as_slice() else {
        return false;
    };
    let spelled_crate = format!("crate::{module}::*");
    let spelled_self = format!("self::{module}::*");
    if only.alias.is_some() || (only.path != spelled_crate && only.path != spelled_self) {
        return false;
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return false;
    };
    parse
        .tree()
        .items()
        .filter_map(|item| match item {
            ast::Item::Use(item) => Some(item),
            _ => None,
        })
        .filter(|item| item.syntax().text().to_string().contains('*'))
        .all(|item| item.attrs().next().is_none())
}

/// Whether some import of `source` binds `name` (by its last segment or an
/// alias).
fn file_imports_name(source: &str, name: &str) -> bool {
    super::super::reveal::flattened_use_paths(source)
        .iter()
        .any(|import| {
            import.alias.as_deref() == Some(name)
                || (!import.path.ends_with('*') && import.path.rsplit("::").next() == Some(name))
        })
}

/// Whether `visibility` is `pub`, `pub(crate)` or `pub(super)`: the forms a
/// sibling module's glob import can see. `pub(self)` and `pub(in ..)` refuse.
fn is_crate_visible(visibility: Option<ast::Visibility>) -> bool {
    let Some(visibility) = visibility else {
        return false;
    };
    let text: String = visibility
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    matches!(text.as_str(), "pub" | "pub(crate)" | "pub(super)")
}

/// The helper's file holds the `fn` as a top-level item with a visibility,
/// once (no nested or second function of its name), and no other top-level
/// item named like it.
fn helper_is_the_visible_top_level_fn(index: &RustIndex, helper: &FunctionSummary) -> bool {
    let defined_once = index
        .functions()
        .iter()
        .filter(|function| function.file == helper.file && function.name == helper.name)
        .count()
        == 1;
    let Some(snapshot) = index.source_syntax.get(index, &helper.file) else {
        return false;
    };
    let Some(tree) = snapshot.tree() else {
        return false;
    };
    let mut visible_fn = 0usize;
    let mut other = 0usize;
    for item in tree.items() {
        let named = ast::AnyHasName::cast(item.syntax().clone())
            .and_then(|item| item.name())
            .is_some_and(|name| name.text().trim_start_matches("r#") == helper.name);
        if !named {
            continue;
        }
        match &item {
            ast::Item::Fn(function) if is_crate_visible(function.visibility()) => visible_fn += 1,
            _ => other += 1,
        }
    }
    defined_once && visible_fn == 1 && other == 0
}

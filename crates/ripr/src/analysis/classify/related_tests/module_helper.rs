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
//!   `<m>::*` (or `crate::<m>::*`, `self::<m>::*`) at the file's top level
//!   beside the test, and no item or import of the file is named like the helper;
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
    if !module_function_is_bound(test, helper, index, &|source, module| {
        the_glob_binds(source, module, &test.name, &helper.name)
    }) {
        return false;
    }
    test.calls.iter().any(|call| {
        call.name == helper.name
            && (test.start_line..=test.end_line).contains(&call.line)
            && helper_transfer::is_direct_call_site(
                &crate::analysis::language::mask_rust_comments_and_strings(&call.text),
                &helper.name,
            )
            && !helper_transfer::test_call_is_shadowed_for_entry(index, test, helper, call.line)
    })
}

/// The test's bare direct calls of the helper's name (#5334).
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
/// local bindings, which the caller still owes (#5334).
pub(super) fn module_helper_is_in_scope(
    test: &TestSummary,
    helper: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    module_function_is_bound(test, helper, index, &|source, module| {
        the_glob_binds(source, module, &test.name, &helper.name)
    })
}

/// Whether the test file's top level binds `function`'s name to `function`,
/// a function of a sibling module file of the same integration-test crate
/// (#20447): by the file's lone glob import, as above, or by the file's one
/// import of the name, `use <m>::name;` after an optional `crate::` or
/// `self::`. The caller rules out a binding of the name in the test's body.
///
/// An explicit import beats a glob beside it, so other globs may stand at the
/// file's top level; one in a nested scope could bind the name there first.
pub(in crate::analysis::classify) fn test_root_binds_module_function(
    test: &TestSummary,
    function: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    module_function_is_bound(test, function, index, &|source, module| {
        the_glob_binds(source, module, &test.name, &function.name)
            || lone_import_is_the_module_item(source, module, &test.name, &function.name)
    })
}

/// Whether the paths alone let `test` mount `function`'s file as a module: a
/// check without a parse, for a caller that holds many same-named functions.
pub(in crate::analysis::classify) fn may_be_mounted_module_function(
    test: &TestSummary,
    function: &FunctionSummary,
) -> bool {
    module_file_name(test, function).is_some()
}

/// The conditions both readings share; `binds` settles the import form from
/// the test file's source and the module's name.
fn module_function_is_bound(
    test: &TestSummary,
    helper: &FunctionSummary,
    index: &RustIndex,
    binds: &dyn Fn(&str, &str) -> bool,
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
    call_identity::file_attributes_preserve_items(index, &test.file)
        && call_identity::file_attributes_preserve_items(index, &helper.file)
        && !call_identity::source_may_splice_items(source, true)
        && !call_identity::source_may_splice_items(&helper_facts.source, true)
        && !declares_extern_crate(source)
        && !declares_extern_crate(&helper_facts.source)
        && !super::test_file_declares_item_named(source, &helper.name)
        && root_mounts_module_once(source, &module)
        && every_import_is_read(source)
        && binds(source, &module)
        && helper_is_the_visible_top_level_fn(index, helper)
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
    let (module, via_mod_rs) = module_file_name(test, helper)?;
    let tests_dir = test.file.parent()?;
    let twin = if via_mod_rs {
        tests_dir.join(format!("{module}.rs"))
    } else {
        tests_dir.join(module).join("mod.rs")
    };
    (index.files().get(&twin).is_none()).then(|| module.to_string())
}

/// `m` for a helper file `tests/<m>.rs`, or `tests/<m>/mod.rs` (then `true`),
/// beside the test file.
fn module_file_name<'h>(
    test: &TestSummary,
    helper: &'h FunctionSummary,
) -> Option<(&'h str, bool)> {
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
    (!module.is_empty() && crate::analysis::classify::helper_transfer::is_identifier(module))
        .then_some((module, via_mod_rs))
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

/// The whole file holds exactly one glob import and it is `<module>::*` after
/// an optional `crate::` or `self::`, unaliased, with no attribute on its `use`
/// item. The file mounts the module, so its bare name is that module: a crate
/// of the same name beside it is an ambiguity error.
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
    let spelled_bare = format!("{module}::*");
    if only.alias.is_some() || ![spelled_crate, spelled_self, spelled_bare].contains(&only.path) {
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

/// Whether the file's lone glob is the module's, stands beside the top-level
/// test, and no import names `name`.
fn the_glob_binds(source: &str, module: &str, test_name: &str, name: &str) -> bool {
    super::glob_and_test_share_the_file_scope(source, test_name)
        && only_glob_is_the_module(source, module)
        && !file_imports_name(source, name)
}

/// Whether exactly one import of the whole file binds `name`, it is
/// `<module>::<name>` after an optional `crate::` or `self::`, unaliased, in a
/// top-level `use` without attributes beside the top-level test, and every glob
/// import of the file is a top-level one.
fn lone_import_is_the_module_item(source: &str, module: &str, test_name: &str, name: &str) -> bool {
    use super::super::reveal::flattened_use_paths;
    let imports = flattened_use_paths(source);
    let binds = |import: &super::super::reveal::UsePath| import_spells(import, name);
    let mut naming = imports.iter().filter(|import| binds(import));
    let (Some(only), None) = (naming.next(), naming.next()) else {
        return false;
    };
    let path = only
        .path
        .strip_prefix("crate::")
        .or_else(|| only.path.strip_prefix("self::"))
        .unwrap_or(&only.path);
    if only.alias.is_some() || path != format!("{module}::{name}") {
        return false;
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return false;
    };
    let top_level_import = parse.tree().items().any(|item| {
        matches!(item, ast::Item::Use(item) if item.attrs().next().is_none()
            && flattened_use_paths(&item.syntax().text().to_string())
                .iter()
                .any(binds))
    });
    let globs = imports
        .iter()
        .filter(|import| import.path.ends_with('*'))
        .count();
    top_level_import && super::top_level_globs_beside_test(source, test_name) == Some(globs)
}

/// Whether the shared import reader sees every `use` of the file: it skips
/// `use{a::b as name};`.
fn every_import_is_read(source: &str) -> bool {
    use super::super::owner_pin::type_binding::import_is_unread;
    crate::analysis::syntax::parse_clean_source_file(source).is_some_and(|parse| {
        !parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Item::cast)
            .any(|item| import_is_unread(&item))
    })
}

/// Whether some import of `source` binds `name` (by its last segment or an
/// alias).
fn file_imports_name(source: &str, name: &str) -> bool {
    super::super::reveal::flattened_use_paths(source)
        .iter()
        .any(|import| import_spells(import, name))
}

/// Whether `import` has `name` as its alias or its last segment. `r#name` is
/// the same name.
fn import_spells(import: &super::super::reveal::UsePath, name: &str) -> bool {
    let name = name.strip_prefix("r#").unwrap_or(name);
    let plain = |text: &str| text.strip_prefix("r#").unwrap_or(text) == name;
    import.alias.as_deref().is_some_and(plain)
        || (!import.path.ends_with('*') && import.path.rsplit("::").next().is_some_and(plain))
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

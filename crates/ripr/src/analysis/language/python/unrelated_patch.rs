//! A patch of a name the owner cannot reach is not a mocked module (#9098).
//!
//! `mocked_module` withholds credit from any related test that uses
//! `patch`/`monkeypatch` syntax, because a substituted callable may stand
//! in for the behavior the test pins. When every mock site in the test is
//! a single-line literal dotted target and no segment of any target is a
//! name the owner's file mentions (its identifiers, callees, imports,
//! re-exporting modules or module stem), and the owner runs only code of its
//! own file on literals ([`own_file`]), the substitution cannot stand in for the owner.
//! An owner that calls into another file keeps the limit, because that code
//! may reach the patched name. So does every ambiguous shape (a non-literal
//! or concatenated target, `patch.dict`, `patch.multiple`, a
//! setitem/delattr, a patch decorator, an unread owner).

mod own_file;

use super::module_constants::{mentions_identifier, visit_exprs_in_statements};
use super::related_tests::is_python_identifier_char;
use super::source_facts::parse_module_result;
use super::{PythonOwner, PythonTest, expr_full_name};
use rustpython_parser::ast::{Constant, Expr};
use std::collections::BTreeSet;
use std::path::Path;

/// Whether every mock site in `test` patches a literal dotted target that
/// shares no name with the owner, so the test is not a mocked module for
/// this owner. Fails closed: any shape it does not recognize returns
/// `false`.
pub(super) fn unrelated_literal_patch(
    test: &PythonTest,
    owner: &PythonOwner,
    owner_source: &str,
) -> bool {
    // A patch decorator's target is not in the stored facts (decorators
    // are names only), so a decorated test keeps the limit.
    if owner_source.is_empty() || test.decorators.iter().any(|d| mentions_patch(d)) {
        return false;
    }
    let Ok(module) = parse_module_result(Path::new("t.py"), &test.body_text) else {
        return false;
    };
    let rustpython_parser::ast::Mod::Module(module) = module else {
        return false;
    };
    let mut targets: Vec<String> = Vec::new();
    // Every call's literal dotted first argument, whatever its callee: an
    // aliased patch (`from unittest.mock import patch as p`, then
    // `p("src.subject.tax_for")`) is not a recognized mock site, so a
    // literal naming the owner keeps the limit wherever it appears.
    let mut call_literals: Vec<String> = Vec::new();
    let mut refused = false;
    visit_exprs_in_statements(&module.body, &mut |expr| {
        let Expr::Call(call) = expr else {
            return;
        };
        if let Some(Expr::Constant(constant)) = call.args.first()
            && let Constant::Str(literal) = &constant.value
            && valid_target(literal)
        {
            call_literals.push(literal.clone());
        }
        let Some(callee) = expr_full_name(call.func.as_ref()) else {
            // An unnamed callee can still end in a mock verb: a call
            // result's `.setattr(...)`, or a `.context()` that hands out
            // a patcher. The `.start()` of a recognized patch call is
            // that call's own machinery, not another site.
            if let Expr::Attribute(attribute) = call.func.as_ref()
                && is_mock_verb(attribute.attr.as_str())
                && !matches!(attribute.value.as_ref(), Expr::Call(inner)
                    if expr_full_name(inner.func.as_ref())
                        .is_some_and(|name| mock_kind(&name).is_some()))
            {
                refused = true;
            }
            return;
        };
        if is_refused_mock_form(&callee) {
            refused = true;
            return;
        }
        let Some(kind) = mock_kind(&callee) else {
            // A call ending in a mock verb under a spelling this reading
            // does not recognize (an aliased fixture's `mp.setattr`, a
            // `MonkeyPatch` handed out by `.context()`) may substitute
            // the owner through that site, so it keeps the limit rather
            // than leaving the recognized sites to exempt the test.
            if callee.rsplit('.').next().is_some_and(is_mock_verb) {
                refused = true;
            }
            return;
        };
        match literal_target(kind, call) {
            Some(target) => targets.push(target),
            None => refused = true,
        }
    });
    if refused || targets.is_empty() {
        return false;
    }
    let owner_names = owner_names(owner, owner_source);
    let names_owner = |target: &String| {
        target
            .split('.')
            .any(|segment| owner_names.contains(segment))
    };
    if call_literals.iter().any(names_owner) {
        return false;
    }
    targets.iter().all(|target| {
        let segments: Vec<&str> = target.split('.').collect();
        segments.len() >= 2
            && segments.iter().all(|segment| is_identifier(segment))
            && !segments
                .iter()
                .any(|segment| owner_names.contains(*segment))
    }) && own_file::called_with_literals(owner, test, &module.body)
        && own_file::stays_in_own_file(owner, owner_source, test)
}

/// Attributes that change what a function runs when they are replaced.
const FUNCTION_INTERNALS: &[&str] = &["__builtins__", "__code__", "__defaults__", "__kwdefaults__"];

/// Whether no attribute stored around `test` (`attribute_store.rs`) is one the
/// owner or the test's own check can reach (#20401). The owner must run only
/// code of its own file on literals ([`own_file`]). A store then matters only
/// when it may change what runs the test, or when its attribute is a name that
/// file binds, a builtin, part of the owner's import path, a function's
/// internals, or a name the test mentions.
pub(super) fn attribute_stores_miss_owner(
    test: &PythonTest,
    owner: &PythonOwner,
    owner_source: &str,
) -> bool {
    let stores = &test.constant_rebinding.attribute_stores;
    if stores.is_empty() || owner_source.is_empty() {
        return false;
    }
    let Ok(rustpython_parser::ast::Mod::Module(module)) =
        parse_module_result(Path::new("t.py"), &test.body_text)
    else {
        return false;
    };
    let mut path_names: BTreeSet<String> = owner
        .file
        .with_extension("")
        .iter()
        .map(|part| part.to_string_lossy().into_owned())
        .collect();
    for module in std::iter::once(owner.qualified_name.as_str())
        .chain(owner.reexport_modules.iter().map(String::as_str))
        .chain(owner.class_reexport_modules.iter().map(String::as_str))
    {
        path_names.extend(module.split('.').map(str::to_string));
    }
    stores.iter().all(|(_, store)| {
        let attribute = store.target.rsplit('.').next().unwrap_or_default();
        store.harmless
            && !FUNCTION_INTERNALS.contains(&attribute)
            && !path_names.contains(attribute)
            && !mentions_identifier(&test.body_text, attribute)
            && !own_file::names(owner, owner_source, attribute)
    }) && own_file::called_with_literals(owner, test, &module.body)
        && own_file::stays_in_own_file(owner, owner_source, test)
}

fn mentions_patch(decorator: &str) -> bool {
    ["patch", "patch.object", "patch.multiple"]
        .iter()
        .any(|form| {
            decorator == *form
                || decorator
                    .strip_suffix(form)
                    .is_some_and(|prefix| prefix.ends_with('.'))
        })
}

/// Call names that substitute behavior at runtime. A call ending in one
/// under a spelling `mock_kind` does not recognize is a mock site this
/// reading cannot judge, so it keeps the limit.
fn is_mock_verb(name: &str) -> bool {
    matches!(
        name,
        "setattr" | "setitem" | "delattr" | "patch" | "object" | "dict" | "multiple" | "context"
    )
}

/// Mock forms whose target can never be read as one literal dotted name.
fn is_refused_mock_form(callee: &str) -> bool {
    callee == "patch.dict"
        || callee.ends_with(".patch.dict")
        || callee == "patch.multiple"
        || callee.ends_with(".patch.multiple")
        || callee == "monkeypatch.setitem"
        || callee == "monkeypatch.delattr"
}

enum MockKind {
    /// `patch("<dotted>", ...)` and its module-qualified spellings.
    StringTarget,
    /// `patch.object(<dotted expr>, "<attr>", ...)` spellings.
    ObjectTarget,
    /// `monkeypatch.setattr(...)`: string or object spelling.
    SetAttr,
}

fn mock_kind(callee: &str) -> Option<MockKind> {
    if callee == "monkeypatch.setattr" {
        return Some(MockKind::SetAttr);
    }
    if callee == "patch.object" || callee.ends_with(".patch.object") {
        return Some(MockKind::ObjectTarget);
    }
    if callee == "patch"
        || callee == "mock.patch"
        || callee == "mocker.patch"
        || callee.ends_with(".mock.patch")
        || callee == "unittest.mock.patch"
    {
        return Some(MockKind::StringTarget);
    }
    None
}

/// The dotted name a mock site substitutes, when it is one string literal
/// (or a dotted expression plus a literal attribute for the object
/// spellings). Anything else is not a literal dotted target.
fn literal_target(kind: MockKind, call: &rustpython_parser::ast::ExprCall) -> Option<String> {
    let first = call.args.first()?;
    if let Expr::Constant(constant) = first
        && let Constant::Str(target) = &constant.value
    {
        return valid_target(target).then(|| target.clone());
    }
    match kind {
        MockKind::StringTarget => None,
        MockKind::ObjectTarget | MockKind::SetAttr => {
            let base = expr_full_name(first)?;
            let Expr::Constant(constant) = call.args.get(1)? else {
                return None;
            };
            let Constant::Str(attr) = &constant.value else {
                return None;
            };
            let target = format!("{base}.{attr}");
            valid_target(&target).then_some(target)
        }
    }
}

/// One line, at least two identifier segments, no empty segment.
fn valid_target(target: &str) -> bool {
    !target.contains(['\n', '\r', ' ', '\t'])
        && target.split('.').count() >= 2
        && target.split('.').all(is_identifier)
}

fn is_identifier(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(|ch: char| ch.is_ascii_digit())
        && text.chars().all(is_python_identifier_char)
}

/// Every name a patched target must not share with the owner: the
/// identifiers its file's source mentions, its own and its re-exporting
/// modules' segments, and its file's module stem.
fn owner_names(owner: &PythonOwner, owner_source: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut word = String::new();
    for ch in owner_source.chars().chain(std::iter::once(' ')) {
        if is_python_identifier_char(ch) {
            word.push(ch);
        } else if !word.is_empty() {
            names.insert(std::mem::take(&mut word));
        }
    }
    for module in std::iter::once(owner.qualified_name.as_str())
        .chain(owner.reexport_modules.iter().map(String::as_str))
        .chain(owner.class_reexport_modules.iter().map(String::as_str))
    {
        for segment in module.split('.') {
            names.insert(segment.to_string());
        }
    }
    names.insert(owner.name.clone());
    if let Some(stem) = owner.file.file_stem().and_then(|stem| stem.to_str()) {
        names.insert(stem.to_string());
    }
    for import in &owner.imports {
        for text in [&import.imported, &import.alias, &import.source_module] {
            for segment in text.split('.') {
                if !segment.is_empty() {
                    names.insert(segment.to_string());
                }
            }
        }
    }
    names
}

#[cfg(test)]
#[path = "unrelated_patch/tests.rs"]
mod tests;

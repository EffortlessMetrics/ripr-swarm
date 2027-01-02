//! A patch of a name the owner cannot reach is not a mocked module (#9098).
//!
//! `mocked_module` withholds credit from any related test that uses
//! `patch`/`monkeypatch` syntax, because a substituted callable may stand
//! in for the behavior the test pins. A patch replaces one attribute, so it
//! changes the owner only when code the owner runs reads that attribute, or
//! when the test finds the owner through it. When every mock site in the test
//! is a single-line literal dotted target, the owner runs only code of its own
//! file on literals ([`own_file`]), and no target names anything that code
//! reads, the substitution cannot stand in for the owner. `demo.greet` is such
//! a target for a `demo.apnumber` that never calls `greet` (#21999). The test
//! may still read that name, so it must read the owner's answer beside
//! literals only ([`answer`]).
//! An owner that calls into another file keeps the limit, because that code
//! may reach the patched name. So does every ambiguous shape (a non-literal
//! or concatenated target, `patch.dict`, `patch.multiple`, a
//! setitem/delattr, a patch decorator, an unread owner).

mod answer;
mod own_file;
mod store_reach;

pub(super) use own_file::{every_expr, every_expr_but_types};
pub(super) use store_reach::StoreReach;

use super::related_tests::{is_python_identifier_char, owner_module_paths};
use super::source_facts::parse_module_result;
use super::{PythonOwner, PythonTest, expr_full_name};
use rustpython_parser::ast::{Constant, Expr, ExprContext, Stmt};
use std::collections::BTreeSet;
use std::path::Path;

/// Whether every mock site in `test` patches a literal dotted target that
/// the owner does not run and the test does not reach it through, so the test
/// is not a mocked module for this owner. The version before the edit counts
/// too: a patch of `suffix` hides `return suffix()` -> `return "th"`. Fails
/// closed: any shape it does not recognize returns `false`.
pub(super) fn unrelated_literal_patch(
    test: &PythonTest,
    owner: &PythonOwner,
    owner_source: &str,
    old_source: Option<&str>,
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
    own_file::every_expr(&module.body, &mut |expr| {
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
    if !own_file::called_with_literals(owner, test, &module.body)
        || !answer::read_alone(owner, test, &module.body, &targets)
    {
        return false;
    }
    let Some(run) = own_file::names_run(owner, owner_source, old_source, test) else {
        return false;
    };
    let Some(path) = names_leading_to(owner, test, &module.body) else {
        return false;
    };
    // A dunder (`demo.apnumber.__code__`, or the same through a local alias of
    // the function) changes the object itself, whatever its spelling.
    call_literals.iter().chain(&targets).all(|target| {
        target.split('.').all(|segment| !run.contains(segment))
            && target
                .rsplit('.')
                .next()
                .is_some_and(|name| !name.starts_with("__") && !path.contains(name))
    })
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

/// What [`literal_target`] reads of a mock site; `None` when `call` is none
/// that [`mock_kind`] knows.
pub(super) fn mock_site_target(call: &rustpython_parser::ast::ExprCall) -> Option<Option<String>> {
    let kind = mock_kind(&expr_full_name(&call.func)?)?;
    Some(literal_target(kind, call))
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

/// The names a test can find the owner through: the segments of its modules,
/// and those of the receiver and the imports behind each call. Replacing one
/// (`patch("pkg.demo")`) hands the test another owner. `None` when a call goes
/// through a local or a fixture, whose origin this does not follow.
fn names_leading_to(
    owner: &PythonOwner,
    test: &PythonTest,
    body: &[Stmt],
) -> Option<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    let mut add = |dotted: &str| {
        names.extend(
            dotted
                .split(['.', '/', '\\'])
                .filter(|segment| !segment.is_empty())
                .map(str::to_owned),
        );
    };
    add(&owner.qualified_name);
    for module in owner_module_paths(&owner.file)
        .iter()
        .chain(&owner.reexport_modules)
        .chain(&owner.class_reexport_modules)
    {
        add(module);
    }
    let mut roots = BTreeSet::new();
    own_file::every_expr(body, &mut |expr| {
        if let Expr::Call(call) = expr
            && let Some(callee) = expr_full_name(&call.func)
            && callee.rsplit('.').next() == Some(owner.name.as_str())
        {
            add(&callee);
            roots.extend(callee.split('.').next().map(str::to_owned));
        }
    });
    let mut followed = !test.fixtures.iter().any(|name| roots.contains(name));
    own_file::every_expr(body, &mut |expr| {
        followed &= !matches!(expr, Expr::Name(name)
            if name.ctx != ExprContext::Load && roots.contains(name.id.as_str()));
    });
    for import in test
        .imports
        .iter()
        .filter(|import| roots.contains(&import.alias))
    {
        add(&import.source_module);
        add(&import.imported);
    }
    followed.then_some(names)
}

#[cfg(test)]
#[path = "unrelated_patch/tests.rs"]
mod tests;

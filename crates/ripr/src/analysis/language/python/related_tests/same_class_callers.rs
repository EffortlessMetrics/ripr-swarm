//! Same-class method callers of a changed method (RIPR-SPEC-0201 slice 2).
//!
//! A private method that tests reach only through another method of its class
//! (`Parser.parse` calls `self._parse`, which calls `self._expression`) has
//! no direct relation. The tests that call such a caller relate to the owner
//! through the weak, reach-only `helper_owner_call` relation, exactly as a
//! module helper relates through the functions that call it (#4568). The
//! relation never carries an oracle, so it never reads `exposed`.
//!
//! Fail-closed:
//! - an edge is a `self.` / `cls.` call or bound-method alias the extractor
//!   records in `same_class_callees` (no `getattr`, `super()`, nested function
//!   or lambda edges);
//! - the owner's name is defined once in its class body, and no other class in
//!   the owner's file defines a method of that name: a subclass override would
//!   take the `self.` call when the test's receiver is a subclass instance;
//! - a name defined more than once in the class body is no hop: the last
//!   definition binds it, and the extractor does not tell which one that is;
//! - the test must relate to the caller through an oracle-eligible relation
//!   of its own, and a non-dunder caller must be called on a receiver bound
//!   to the class (`Parser().parse(`, `p = Parser()` then `p.parse(`), so a
//!   test that only mentions the class, or calls a namesake method on another
//!   receiver, relates nothing (construction relates `__init__`);
//! - the test body must name the owner's class through an import of its
//!   module, must not name another workspace class that defines a method of
//!   the owner's name, and must not replace that name (a patch helper,
//!   `setattr`/`delattr`, `obj.name` as the target of any assignment form,
//!   tuple, `for`, `with` or `del`, or its own `def name(` in the body; a
//!   body that does not parse counts as replacing it), and must carry no
//!   patch decorator.
//!
//! The reference is read from the test body only, so a test that builds the
//! instance in a pytest fixture or a unittest `setUp` relates nothing through
//! this route (a false gap, not a false credit); a subclass defined at module
//! level of the test file is not seen either. The same filter applies to a
//! protocol-dunder caller of a method owner, so a test that patches the owner
//! no longer relates through the dunder.
//!
//! An edge is read from the extractor's call list, which over-approximates: a
//! `self.` call under a dead branch or after a `return` still counts. That
//! only widens the weak reach reading; it never grants an oracle.

use super::super::module_constants::visit_statements;
use super::super::source_facts::parse_module_result;
use super::super::{PythonOwner, PythonTest};
use super::{
    body_calls_method_on_owner_bound_receiver, instance_bound_receivers, owner_class_locals,
    test_references_owner_class,
};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{Expr, Mod, Stmt};
use std::path::Path;

/// Most `self.` hops followed backwards from the owner, the bound RIPR-SPEC-0201
/// and the dunder-entry search use.
const MAX_SAME_CLASS_CALL_DEPTH: usize = 5;

/// Dunders that never run as part of an instance call a test makes.
const NON_CALLER_DUNDERS: [&str; 2] = ["__init_subclass__", "__del__"];

/// Same-class methods whose `self.` / `cls.` call path reaches `owner` within
/// [`MAX_SAME_CLASS_CALL_DEPTH`] hops, nearest first, then by name. Empty for
/// a non-method owner, a dunder owner, or an owner whose name another method
/// of its file may also bind.
pub(super) fn same_class_method_callers<'o>(
    owner: &PythonOwner,
    owners: &'o [PythonOwner],
) -> Vec<&'o PythonOwner> {
    if !is_method(owner) || owner.class_path.is_empty() || is_dunder(&owner.name) {
        return Vec::new();
    }
    let mut defined_once = 0usize;
    for other in owners {
        if other.file != owner.file || !is_method(other) || other.name != owner.name {
            continue;
        }
        if other.class_path != owner.class_path {
            // Another class of the file may subclass the owner's class and
            // override the method the `self.` call dispatches to.
            return Vec::new();
        }
        defined_once += 1;
    }
    if defined_once != 1 {
        return Vec::new();
    }
    let class_methods: Vec<&'o PythonOwner> = owners
        .iter()
        .filter(|other| {
            other.file == owner.file && other.class_path == owner.class_path && is_method(other)
        })
        .collect();
    // A name defined more than once in the class body binds only its last
    // definition, which the extractor does not tell apart, so no hop runs
    // through any of them (#18375 review): an earlier `_middle` that calls
    // the owner must not stand for a later one that does not.
    let defined_once_in_class = |name: &str| {
        class_methods
            .iter()
            .filter(|method| method.name == name)
            .count()
            == 1
    };
    let methods: Vec<&'o PythonOwner> = class_methods
        .iter()
        .copied()
        .filter(|other| {
            other.name != owner.name
                && !NON_CALLER_DUNDERS.contains(&other.name.as_str())
                && defined_once_in_class(&other.name)
        })
        .collect();
    let mut callers: Vec<&'o PythonOwner> = Vec::new();
    let mut frontier: Vec<&str> = vec![owner.name.as_str()];
    for _ in 0..MAX_SAME_CLASS_CALL_DEPTH {
        let mut hop: Vec<&'o PythonOwner> = methods
            .iter()
            .copied()
            .filter(|method| {
                !callers.iter().any(|seen| std::ptr::eq(*seen, *method))
                    && method
                        .same_class_callees
                        .iter()
                        .any(|callee| frontier.contains(&callee.as_str()))
            })
            .collect();
        if hop.is_empty() {
            break;
        }
        hop.sort_by(|left, right| left.name.cmp(&right.name));
        frontier = hop.iter().map(|method| method.name.as_str()).collect();
        callers.extend(hop);
    }
    callers
}

/// Whether a test that relates to a same-class caller of `owner` keeps that
/// reach (#18332 review): it references the owner's class through an import
/// of the owner's module, names no other class that defines a method of the
/// owner's name (a subclass or namesake whose method the call may run
/// instead), and does not patch the owner's name.
///
/// A same-class caller other than a dunder must also be called on a receiver
/// bound to the owner's class (`Parser(...).parse(`, `p = Parser(...)` then
/// `p.parse(`, `Parser.parse(`, or a setup/fixture instance; RIPR-SPEC-0201
/// item 3, #18375 review): an independent reference to the class beside
/// `Other().parse()` does not reach the owner. A dunder caller keeps the
/// receiver binding its own protocol or construction relation established.
/// An unknown caller name relates nothing.
pub(super) fn test_keeps_same_class_reach(
    test: &PythonTest,
    caller: &str,
    owner: &PythonOwner,
    owners: &[PythonOwner],
) -> bool {
    if !test_references_owner_class(test, owner, &owner.class_path) {
        return false;
    }
    let Some(caller) = owners.iter().find(|candidate| {
        candidate.file == owner.file
            && candidate.class_path == owner.class_path
            && candidate.qualified_name == caller
    }) else {
        return false;
    };
    if !is_dunder(&caller.name) && !calls_caller_on_class_bound_receiver(test, owner, caller) {
        return false;
    }
    let body = test.body_text.as_str();
    // `__post_init__` is a constructor hook only of a generated dataclass
    // initializer; a plain class never dispatches it, so only an explicit
    // mention of it in the test keeps the reach (#18946 review).
    if caller.name == "__post_init__" && !contains_word(body, "__post_init__") {
        return false;
    }
    if chain_may_be_replaced(test, owner, caller, owners) {
        return false;
    }
    // A `@mock.patch.object(Class, "name")` decorator is kept apart from the
    // body text, and only by name, so any patch decorator withholds the reach.
    if test
        .decorators
        .iter()
        .any(|decorator| decorator.contains("patch"))
    {
        return false;
    }
    !owners.iter().any(|other| {
        is_method(other)
            && other.name == owner.name
            && !(other.file == owner.file && other.class_path == owner.class_path)
            && other
                .class_path
                .rsplit('.')
                .next()
                .is_some_and(|class| !class.is_empty() && contains_word(body, class))
    })
}

/// Whether the test may replace the owner or a same-class method on the call
/// route to it (#18946 review). The owner and every intermediate caller use
/// the full replacement guard; the entry caller, which the test names to call
/// it, is withheld only by a parsed replacement, or a patch helper that names
/// it as a quoted target (`"show"`, `"pkg.Gauge.show"`). A `patch` helper
/// imported under another name (`from unittest.mock import patch as swap`)
/// leaves no writer spelling in the body, so such an import withholds when the
/// body names a route method at all.
fn chain_may_be_replaced(
    test: &PythonTest,
    owner: &PythonOwner,
    entry: &PythonOwner,
    owners: &[PythonOwner],
) -> bool {
    let body = test.body_text.as_str();
    let aliased_patch_import = test.imports.iter().any(|import| {
        [&import.imported, &import.alias, &import.source_module]
            .iter()
            .any(|name| {
                let lower = name.to_ascii_lowercase();
                lower.contains("patch") || lower.contains("mock")
            })
    });
    let route_replaced = |name: &str| {
        replaces_owner_name(body, name) || (aliased_patch_import && contains_word(body, name))
    };
    if route_replaced(&owner.name) {
        return true;
    }
    // A patch writer aimed at the owner's class may replace any route method,
    // and its name may be one ripr cannot read (`patch.object(Gauge, name)`,
    // `setattr(Gauge, "_" + "x", ...)`, `vars(Gauge)[...]`), so any such
    // writer withholds the reach, readable name or not (#18946 review).
    if (aliased_patch_import || has_patch_writer(body))
        && writes_into_class(body, owner_class_name(owner))
    {
        return true;
    }
    if same_class_method_callers(owner, owners)
        .iter()
        .any(|method| method.name != entry.name && route_replaced(&method.name))
    {
        return true;
    }
    if (aliased_patch_import
        || ["patch", "setattr", "monkeypatch"]
            .iter()
            .any(|w| body.contains(w)))
        && names_quoted_target(body, &entry.name)
    {
        return true;
    }
    parsed_replaces_name(body, &entry.name)
}

fn owner_class_name(owner: &PythonOwner) -> &str {
    owner.class_path.rsplit('.').next().unwrap_or_default()
}

fn has_patch_writer(body: &str) -> bool {
    [
        "patch",
        "setattr",
        "monkeypatch",
        "mocker",
        "vars(",
        "__dict__",
    ]
    .iter()
    .any(|writer| body.contains(writer))
}

/// Whether `body` (whitespace ignored) passes the class itself to a writer or
/// names it inside a dotted patch-target string.
fn writes_into_class(body: &str, class: &str) -> bool {
    if class.is_empty() {
        return false;
    }
    let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    [
        format!("object({class},"),
        format!("setattr({class},"),
        format!("vars({class})"),
        format!("{class}.__dict__"),
        format!("\"{class}."),
        format!("'{class}."),
        format!(".{class}."),
        // Module-qualified class arguments: `patch.object(pkg.Gauge, n)`,
        // `setattr(mod.Gauge, n, v)`, `vars(mod.Gauge)`.
        format!(".{class},"),
        format!(".{class})"),
    ]
    .iter()
    .any(|pattern| compact.contains(pattern.as_str()))
}

/// Whether `body` holds `name` as a quoted patch target: `"name"`, `'name'`,
/// or the last segment of a dotted string (`"pkg.Gauge.name"`).
fn names_quoted_target(body: &str, name: &str) -> bool {
    ["\"", "'"].iter().any(|quote| {
        body.contains(&format!("{quote}{name}{quote}")) || body.contains(&format!(".{name}{quote}"))
    })
}

/// Whether the caller's own receiver in the test is bound to the owner's
/// class: the class locals the test imports from the owner's module, called
/// through, constructed inline or bound once to a local, or a setup-hook or
/// literal fixture instance of the class (the receiver shapes the strong
/// method relation already trusts).
fn calls_caller_on_class_bound_receiver(
    test: &PythonTest,
    owner: &PythonOwner,
    caller: &PythonOwner,
) -> bool {
    let class = owner.class_path.as_str();
    owner_class_locals(test, caller, class).iter().any(|local| {
        body_calls_method_on_owner_bound_receiver(&test.body_text, local, &caller.name)
    }) || !instance_bound_receivers(test, caller, class, &caller.name).is_empty()
}

/// Whether the test body may replace the owner's method: a patch helper or
/// `setattr`/`delattr` with the name in the body, an assignment, annotated
/// assignment, augmented assignment, `for`/`with` target or `del` of
/// `<anything>.<name>` (through tuple and list targets), or its own `def
/// <name>` (a subclass defined in the test that overrides the method). A body
/// that does not parse reads as replacing it (#18375 review).
fn replaces_owner_name(body: &str, name: &str) -> bool {
    if !contains_word(body, name) {
        return false;
    }
    if ["patch", "setattr", "delattr", "monkeypatch"]
        .iter()
        .any(|writer| body.contains(writer))
    {
        return true;
    }
    parsed_replaces_name(body, name)
}

/// The parsed half of [`replaces_owner_name`]: a `def <name>` or an
/// assignment-form target of `<anything>.<name>`; an unparsable body counts as
/// replacing it when it names the method.
fn parsed_replaces_name(body: &str, name: &str) -> bool {
    if !contains_word(body, name) {
        return false;
    }
    if body.contains(&format!("def {name}(")) {
        return true;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<same-class-reach>"), body) else {
        return true;
    };
    let mut replaced = false;
    visit_statements(&module.body, &mut |statement| {
        replaced = replaced
            || match statement {
                Stmt::Assign(assign) => assign
                    .targets
                    .iter()
                    .any(|target| targets_attribute(target, name)),
                Stmt::AnnAssign(assign) => targets_attribute(&assign.target, name),
                Stmt::AugAssign(assign) => targets_attribute(&assign.target, name),
                Stmt::Delete(delete) => delete
                    .targets
                    .iter()
                    .any(|target| targets_attribute(target, name)),
                Stmt::For(stmt) => targets_attribute(&stmt.target, name),
                Stmt::AsyncFor(stmt) => targets_attribute(&stmt.target, name),
                Stmt::With(stmt) => stmt.items.iter().any(|item| {
                    item.optional_vars
                        .as_deref()
                        .is_some_and(|target| targets_attribute(target, name))
                }),
                Stmt::AsyncWith(stmt) => stmt.items.iter().any(|item| {
                    item.optional_vars
                        .as_deref()
                        .is_some_and(|target| targets_attribute(target, name))
                }),
                Stmt::FunctionDef(function) => function.name.as_str() == name,
                Stmt::AsyncFunctionDef(function) => function.name.as_str() == name,
                _ => false,
            };
    });
    replaced
}

/// Whether an assignment target writes `<anything>.<name>`, through tuple,
/// list and starred targets.
fn targets_attribute(target: &Expr, name: &str) -> bool {
    match target {
        Expr::Attribute(attribute) => attribute.attr.as_str() == name,
        Expr::Tuple(tuple) => tuple.elts.iter().any(|elt| targets_attribute(elt, name)),
        Expr::List(list) => list.elts.iter().any(|elt| targets_attribute(elt, name)),
        Expr::Starred(starred) => targets_attribute(&starred.value, name),
        _ => false,
    }
}

fn contains_word(text: &str, word: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(idx, _)| {
        !text[..idx].chars().next_back().is_some_and(ident)
            && !text[idx + word.len()..].chars().next().is_some_and(ident)
    })
}

fn is_method(owner: &PythonOwner) -> bool {
    matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    )
}

fn is_dunder(name: &str) -> bool {
    name.len() > 4 && name.starts_with("__") && name.ends_with("__")
}

#[cfg(test)]
mod tests;

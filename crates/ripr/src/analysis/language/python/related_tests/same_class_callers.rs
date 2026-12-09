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
//! - the test must relate to the caller through an oracle-eligible relation
//!   of its own (a call on a receiver bound to the class, or construction for
//!   `__init__`), so a test that only mentions the class relates nothing;
//! - the test body must name the owner's class through an import of its
//!   module, must not name another workspace class that defines a method of
//!   the owner's name, and must not replace that name (a patch helper,
//!   `setattr`/`delattr`, `obj.name = ...`, or its own `def name(` in the
//!   body), and must carry no patch decorator.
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

use super::super::{PythonOwner, PythonTest};
use super::test_references_owner_class;
use crate::domain::OwnerKind;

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
    let methods: Vec<&'o PythonOwner> = owners
        .iter()
        .filter(|other| {
            other.file == owner.file
                && other.class_path == owner.class_path
                && is_method(other)
                && other.name != owner.name
                && !NON_CALLER_DUNDERS.contains(&other.name.as_str())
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
pub(super) fn test_keeps_same_class_reach(
    test: &PythonTest,
    owner: &PythonOwner,
    owners: &[PythonOwner],
) -> bool {
    if !test_references_owner_class(test, owner, &owner.class_path) {
        return false;
    }
    let body = test.body_text.as_str();
    // A `@mock.patch.object(Class, "name")` decorator is kept apart from the
    // body text, and only by name, so any patch decorator withholds the reach.
    if replaces_owner_name(body, &owner.name)
        || test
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

/// Whether the test body may replace the owner's method: a patch helper or
/// `setattr`/`delattr` with the name in the body, an assignment to
/// `<anything>.<name>`, or its own `def <name>` (a subclass defined in the
/// test that overrides the method).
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
    if body.contains(&format!("def {name}(")) {
        return true;
    }
    let attribute = format!(".{name}");
    body.match_indices(&attribute).any(|(idx, _)| {
        let after = &body[idx + attribute.len()..];
        if after.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
            return false;
        }
        let rest = after.trim_start();
        rest.starts_with('=') && !rest.starts_with("==")
    })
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

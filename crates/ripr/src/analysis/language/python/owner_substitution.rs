//! A test body that replaces the changed owner without a mock-library call
//! the `mocked_module` limit spells (#17969).
//!
//! `a.make = MagicMock(return_value=6)` followed by `assert a.make(2) == 6`
//! never runs the real `A.make`: the assertion reads the stand-in. The
//! `mocked_module` limit reads `patch(...)` and `monkeypatch.setattr(...)`
//! forms; this module adds the forms that name the owner itself, so a test
//! that uses them keeps that limit:
//!
//! - assignment to an attribute spelled like the owner (`a.make = ...`,
//!   `A.make = ...`, `m.price = ...`); for a module function the receiver
//!   must be a name the test imports, since `item.price = 3` on a data object
//!   is no substitution;
//!   an owner decorated `@property` or `@<name>.setter` is left alone, as an
//!   assignment or `setattr` there runs the setter;
//! - a `setattr(...)` or `__setattr__(...)` call on any receiver (builtin `setattr`, a
//!   `monkeypatch` fixture under another name, `MonkeyPatch.context()`)
//!   whose arguments spell the owner's name as a string;
//! - a store into `__dict__["<owner>"]`;
//! - `patch` imported under another name (`from unittest.mock import patch
//!   as fake`) and called.
//!
//! Not read: a same-file helper that performs the substitution for the test,
//! and a module-level rebinding of an imported class. Those keep the earlier
//! reading.

use super::related_tests::PythonHiddenCode;
use super::{PythonOwner, PythonTest};
use crate::domain::OwnerKind;

/// Whether `test`'s body replaces `owner` by one of the forms above.
pub(super) fn body_replaces_owner(test: &PythonTest, owner: &PythonOwner) -> bool {
    let body = test.body_text.as_str();
    let name = owner.name.as_str();
    if name.is_empty() {
        return false;
    }
    // `a.size = 3` or `setattr(a, "size", 3)` on a property runs its setter
    // (or raises); it is a call of the owner, not a stand-in for it.
    let property = owner.decorators.iter().any(|decorator| {
        decorator == "property" || decorator.ends_with(".setter") || decorator.ends_with(".deleter")
    });
    let stores = !property
        && (assigns_owner_attribute(test, owner, body, name)
            || setattr_names_owner(body, name)
            || stores_owner_in_dict(body, name));
    stores || calls_patch_alias(test, body)
}

fn is_identifier_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// `<receiver>.<name> = value` (not `==`) outside comments and strings.
fn assigns_owner_attribute(test: &PythonTest, owner: &PythonOwner, body: &str, name: &str) -> bool {
    let needle = format!(".{name}");
    let mut hidden = PythonHiddenCode::new(body);
    body.match_indices(&needle).any(|(at, _)| {
        let rest = &body[at + needle.len()..];
        if rest.chars().next().is_some_and(is_identifier_char) {
            return false;
        }
        let after = rest.trim_start_matches([' ', '\t']);
        let annotated = after.starts_with(':');
        if !(after.starts_with('=') && !after.starts_with("==")) && !annotated {
            return false;
        }
        if hidden.hides(at) {
            return false;
        }
        // The receiver chain must start the statement (`a.make = ...`), so a
        // keyword argument or a comparison is not read as a store.
        let line_start = body[..at].rfind('\n').map_or(0, |newline| newline + 1);
        let receiver = body[line_start..at].trim_start();
        let plain_chain = !receiver.is_empty()
            && receiver
                .chars()
                .all(|ch| is_identifier_char(ch) || ch == '.');
        if !plain_chain || annotated {
            return false;
        }
        // A method is replaced through any receiver; a free function only
        // through a name the test imports.
        if owner.owner_kind != Some(OwnerKind::Function) {
            return true;
        }
        let root = receiver.split('.').next().unwrap_or_default();
        test.imports.iter().any(|import| import.alias == root)
    })
}

/// A `setattr(` or `__setattr__(` call whose argument text spells `"<name>"` or ends a dotted
/// string target with `.<name>`.
fn setattr_names_owner(body: &str, name: &str) -> bool {
    let mut hidden = PythonHiddenCode::new(body);
    // `setattr(` also ends `monkeypatch.setattr(`; the dunder is the same
    // store spelled as a method (`stats.__setattr__("make", stub)`).
    let mut calls: Vec<(usize, usize)> = ["setattr(", "__setattr__("]
        .iter()
        .flat_map(|needle| {
            body.match_indices(needle)
                .map(|(at, call)| (at, at + call.len()))
        })
        .collect();
    calls.sort_unstable();
    calls.into_iter().any(|(at, arguments_start)| {
        if hidden.hides(at) {
            return false;
        }
        let arguments = &body[arguments_start..];
        let end = arguments.find('\n').unwrap_or(arguments.len());
        let arguments = &arguments[..end];
        ['"', '\''].iter().any(|quote| {
            arguments.contains(&format!("{quote}{name}{quote}"))
                || arguments.contains(&format!(".{name}{quote}"))
        })
    })
}

/// `__dict__["<name>"] = ...`.
fn stores_owner_in_dict(body: &str, name: &str) -> bool {
    ['"', '\''].iter().any(|quote| {
        let needle = format!("__dict__[{quote}{name}{quote}]");
        body.match_indices(&needle).any(|(at, _)| {
            let after = body[at + needle.len()..].trim_start_matches([' ', '\t']);
            after.starts_with('=') && !after.starts_with("==")
        })
    })
}

/// A call of `patch` imported under another name, or of its `.object` /
/// `.multiple` / `.dict` forms.
fn calls_patch_alias(test: &PythonTest, body: &str) -> bool {
    test.imports
        .iter()
        .filter(|import| import.imported == "patch" && import.alias != "patch")
        .filter(|import| import.source_module.contains("mock"))
        .any(|import| {
            let mut hidden = PythonHiddenCode::new(body);
            body.match_indices(import.alias.as_str())
                .any(|(at, alias)| {
                    let before_ok = !body[..at]
                        .chars()
                        .next_back()
                        .is_some_and(is_identifier_char);
                    let rest = &body[at + alias.len()..];
                    let called = rest.starts_with('(')
                        || rest.starts_with(".object(")
                        || rest.starts_with(".multiple(")
                        || rest.starts_with(".dict(");
                    before_ok && called && !hidden.hides(at)
                })
        })
}

//! A test body that replaces the changed owner without a mock-library call
//! the `mocked_module` limit spells (#17969).
//!
//! `a.make = MagicMock(return_value=6)` followed by `assert a.make(2) == 6`
//! never runs the real `A.make`: the assertion reads the stand-in. The
//! `mocked_module` limit reads `patch(...)` and `monkeypatch.setattr(...)`
//! forms in `static_limits.rs`; this module adds the forms that name the
//! owner itself. It only takes credit away: [`stand_in_limit`] is asked once
//! an assertion would credit the edit, and looks at the test that holds that
//! assertion. For an edit inside a raise's arguments, which a spelled class
//! name does not credit (#20640), [`every_strong_test_stand_in_limit`] names
//! the limit instead of a test that never runs the raise. A reading another rule already withheld (`bound_receiver_guard`
//! keeps `weakly_exposed` for a method replaced on its receiver) stands, and
//! so does credit from a test that leaves the owner in place. The forms:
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
//!   for a module function both forms need the same imported receiver as
//!   the assignment (`setattr(item, "price", 3)` on a data object is no
//!   substitution), or a dotted string target (`"shop.price"`);
//! - `patch` imported under another name (`from unittest.mock import patch
//!   as fake`) and called.
//!
//! Not read: a same-file helper that performs the substitution for the test,
//! and a module-level rebinding of an imported class. Those keep the earlier
//! reading here; `bound_receiver_guard.rs` withholds a method's credit for both
//! (#19495, #22176).

use super::related_tests::{PythonHiddenCode, PythonRelatedCandidate, strongest_rank};
use super::sink_alignment::CreditedAssertion;
use super::static_limits::PythonStaticLimit;
use super::{PythonOwner, PythonTest};
use crate::domain::{OracleStrength, OwnerKind, StaticLimitKind};

/// The `mocked_module` limit when the test holding the `credited` assertion
/// replaces `owner` in its body. Without a named assertion any related test
/// that carries an oracle can hold the credit, so each of them is read.
pub(super) fn stand_in_limit(
    credited: Option<&CreditedAssertion>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    owner: &PythonOwner,
) -> Option<PythonStaticLimit> {
    related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .map(|candidate| candidate.test)
        .filter(|test| {
            credited.is_none_or(|credited| {
                test.name == credited.test_name && test.file == credited.test_file
            })
        })
        .any(|test| body_replaces_owner(test, owner))
        .then(|| replaced_owner_limit(owner))
}

/// The `mocked_module` limit when no assertion is credited and every strong
/// related test replaces `owner` in its body, so no test runs the edit. One
/// strong test that leaves the owner in place can be strengthened, and the
/// finding keeps the reading it had.
pub(super) fn every_strong_test_stand_in_limit(
    related_candidates: &[PythonRelatedCandidate<'_>],
    owner: &PythonOwner,
) -> Option<PythonStaticLimit> {
    let mut strong = related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .map(|candidate| candidate.test)
        .filter(|test| strongest_rank(test) >= OracleStrength::Strong.rank())
        .peekable();
    strong.peek()?;
    strong
        .all(|test| body_replaces_owner(test, owner))
        .then(|| replaced_owner_limit(owner))
}

fn replaced_owner_limit(owner: &PythonOwner) -> PythonStaticLimit {
    PythonStaticLimit {
        kind: StaticLimitKind::MockedModule,
        evidence: format!(
            "static_limit mocked_module: related test replaces `{}` before asserting on it",
            owner.name
        ),
        missing: format!(
            "Static limit `mocked_module`: the related Python test assigns or patches a stand-in over `{}`, so its assertion reads the stand-in; static evidence cannot tell whether any test runs the changed code.",
            owner.name
        ),
    }
}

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
            || setattr_names_owner(test, owner, body, name)
            || stores_owner_in_dict(test, owner, body, name));
    stores || calls_patch_alias(test, body)
}

fn is_identifier_char(ch: char) -> bool {
    crate::analysis::is_name_letter(ch) || ch == '_'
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
        receiver_can_hold_owner(test, owner, receiver)
    })
}

/// A method is replaced through any receiver; a free function only through
/// a name the test imports (`shop.price = ...`, `setattr(shop, "price", ...)`),
/// since `item.price = 3` or `setattr(item, "price", 3)` on a data object is
/// no substitution.
fn receiver_can_hold_owner(test: &PythonTest, owner: &PythonOwner, receiver: &str) -> bool {
    if owner.owner_kind != Some(OwnerKind::Function) {
        return true;
    }
    let root: String = receiver
        .trim_start()
        .chars()
        .take_while(|ch| is_identifier_char(*ch))
        .collect();
    !root.is_empty() && test.imports.iter().any(|import| import.alias == root)
}

/// The dotted name chain that ends just before `at` (`stats` in
/// `stats.__setattr__(`), without the trailing dot.
fn chain_before(body: &str, at: usize) -> &str {
    let head = &body[..at];
    let start = head
        .rfind(|ch: char| !(is_identifier_char(ch) || ch == '.'))
        .map_or(0, |index| {
            index + head[index..].chars().next().map_or(1, char::len_utf8)
        });
    head[start..].trim_end_matches('.')
}

/// A `setattr(` or `__setattr__(` call whose argument text spells `"<name>"` or ends a dotted
/// string target with `.<name>`.
fn setattr_names_owner(test: &PythonTest, owner: &PythonOwner, body: &str, name: &str) -> bool {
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
        // A dotted string target (`"shop.price"`) names the module itself.
        // A bare `"price"` names an attribute of the object stored into: the
        // first argument of `setattr(`, or the receiver of `__setattr__(`.
        let dunder = body[..arguments_start].ends_with("__setattr__(");
        let target = if dunder {
            chain_before(body, at)
        } else {
            arguments
        };
        ['"', '\''].iter().any(|quote| {
            arguments.contains(&format!(".{name}{quote}"))
                || (arguments.contains(&format!("{quote}{name}{quote}"))
                    && receiver_can_hold_owner(test, owner, target))
        })
    })
}

/// `__dict__["<name>"] = ...`.
fn stores_owner_in_dict(test: &PythonTest, owner: &PythonOwner, body: &str, name: &str) -> bool {
    ['"', '\''].iter().any(|quote| {
        let needle = format!("__dict__[{quote}{name}{quote}]");
        body.match_indices(&needle).any(|(at, _)| {
            let after = body[at + needle.len()..].trim_start_matches([' ', '\t']);
            after.starts_with('=')
                && !after.starts_with("==")
                && receiver_can_hold_owner(test, owner, chain_before(body, at))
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

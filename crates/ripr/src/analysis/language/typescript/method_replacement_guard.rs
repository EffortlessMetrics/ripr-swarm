//! Replaced class methods (#15950, #6980).
//!
//! A method owner reached through a constructed receiver (`const c = new
//! Cart(); c.apply(...)`) or through its class (`Cart.make(...)`) is credited
//! on the member name. When the test file replaces that member, the call runs
//! the replacement and the changed body never executes:
//!
//! ```ts
//! c.apply = () => 100;
//! vi.spyOn(Cart.prototype, 'apply').mockReturnValue(100);
//! sinon.stub(c, 'apply').returns(100);
//! mock.method(c, 'apply', () => 100);
//! ```
//!
//! [`method_replaced_in_test`] refuses the relation, fail-closed, when the
//! file names the member in a replacement call or a member assignment. A spy
//! keeps the relation only when [`harmless_spies`] shows that the method runs
//! as written.

use super::class_entries;
use super::classifier::balanced_close_offset;
use super::related_tests::is_javascript_identifier_char;
use super::tests_extract::second_argument_literal;
use super::types::TypeScriptTest;

mod harmless_spies;
mod spied_objects;
pub(crate) use harmless_spies::{harmless_spy_members, members_replaced_by_variable_name};

/// Calls whose second argument names the member they replace or wrap:
/// `spyOn(obj, 'm')`, sinon `stub` / `replace` / `replaceGetter` /
/// `replaceSetter`, node:test `mock.method`, Jest `replaceProperty`.
pub(super) const REPLACEMENT_CALLS: [&str; 7] = [
    "spyOn",
    "stub",
    "replace",
    "replaceGetter",
    "replaceSetter",
    "method",
    "replaceProperty",
];

/// `true` when the test's file may replace the member `name`.
///
/// Two sources, either refuses:
///
/// - the file-wide replacement names (`member_replacements_in_file`): a
///   `spyOn`/`stub`/`replace`/mock argument or a `.name =` target anywhere in
///   the file, hooks included. The any-name marker alone does not refuse an
///   ordinary method: a `.mock.calls` read or an index assignment sets it, and
///   refusing on it would withhold nearly every method relation;
/// - the test body itself: a member assignment, a `defineProperty` or a
///   prototype `delete` naming it, or a replacement call whose member
///   argument is the literal name. The body is read directly because the
///   any-name marker hides the file's names.
///
/// A member whose every spy is harmless (`harmless_spies_in_file`) is not
/// refused for those spies. A spy whose member is a variable refuses the class
/// it stands on (`members_replaced_by_variable_name`). `owner_classes` answers
/// the names the test file has for the class of the method.
pub(crate) fn method_replaced_in_test(
    test: &TypeScriptTest,
    name: &str,
    owner_classes: impl FnOnce() -> Vec<String>,
) -> bool {
    let owner_classes = std::cell::LazyCell::new(owner_classes);
    if replaced_by_variable_name(test, name, || owner_classes.as_slice()) {
        return true;
    }
    let harmless = spies_are_harmless(test, name, || owner_classes.as_slice());
    if test.member_replacements_in_file.iter().any(|replaced| {
        (replaced == name && !harmless)
            || replaced == super::tests_extract::MEMBER_REPLACEMENT_PROTOTYPE
    }) {
        return true;
    }
    // Read unmasked: `defineProperty(c, 'apply', ...)` names the member in a
    // string, and a match inside a comment or string only withholds.
    !harmless && class_entries::assigns_member_named(&test.body_text, name)
        || bracket_assigns_member_named(&test.body_text, name)
        || replacement_call_names_member(&test.body_text, name, harmless)
}

/// `member_replacements_in_file` holds `member@Class` for a spy whose member
/// is a variable, and that may be `name` on the class under test.
fn replaced_by_variable_name<'c>(
    test: &TypeScriptTest,
    name: &str,
    owner_classes: impl Fn() -> &'c [String],
) -> bool {
    test.member_replacements_in_file.iter().any(|entry| {
        entry.split_once('@').is_some_and(|(member, class)| {
            (member == "*" || member == name)
                && (class == "*"
                    || owner_classes().is_empty()
                    || !is_of_another_class(class, owner_classes()))
        })
    })
}

/// Whether the object a spy stands on, as `spied_objects` names it, is not an
/// instance of the class under test.
fn is_of_another_class(spied: &str, owner_classes: &[String]) -> bool {
    let is_owner = |class: &str| owner_classes.iter().any(|owner| owner == class);
    match spied.strip_prefix('.') {
        // `users.repo` is not the `Users` under test, but `app.users` may be.
        Some(holder) => is_owner(holder),
        None => !is_owner(spied),
    }
}

/// `harmless_spies_in_file` holds `name`, or `name@Class` for each other class
/// that a spy replaces it on.
fn spies_are_harmless<'c>(
    test: &TypeScriptTest,
    name: &str,
    owner_classes: impl FnOnce() -> &'c [String],
) -> bool {
    let mut others = Vec::new();
    for entry in test.harmless_spies_in_file.iter() {
        match entry.split_once('@') {
            None if entry == name => return true,
            Some((member, class)) if member == name => others.push(class),
            _ => {}
        }
    }
    if others.is_empty() {
        return false;
    }
    let owner_classes = owner_classes();
    !owner_classes.is_empty()
        && others
            .iter()
            .all(|class| is_of_another_class(class, owner_classes))
}

#[cfg(test)]
thread_local! {
    /// How often this thread searched a test for a replaced sibling entry.
    pub(super) static ENTRY_REPLACEMENT_SCANS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// An indirect same-class call keeps a call-through spy (#9942). Use the
/// file's known substitutions, which include fabrications in setup hooks,
/// instead of the broader list of every spied member. As with assignments
/// in the body, the receiver may be the instance or its prototype.
pub(super) fn class_entry_replaced_in_test(test: &TypeScriptTest, name: &str) -> bool {
    #[cfg(test)]
    ENTRY_REPLACEMENT_SCANS.with(|count| count.set(count.get() + 1));
    class_entries::assigns_member_named(&test.body_text, name)
        || bracket_assigns_member_named(&test.body_text, name)
        || test.function_replacements_in_file.iter().any(|entry| {
            entry
                .split_once('.')
                .map_or(entry.as_str(), |(_, member)| member)
                == name
        })
}

/// `true` when `body` assigns through a literal bracket key naming the
/// member: `c['apply'] = fake`, `Cart.prototype["apply"] ||= fake`.
fn bracket_assigns_member_named(body: &str, name: &str) -> bool {
    ['\'', '"', '`'].iter().any(|quote| {
        let key = format!("[{quote}{name}{quote}]");
        body.match_indices(&key).any(|(idx, _)| {
            let rest = body[idx + key.len()..].trim_start();
            // A compound operator (`||=`, `??=`, `&&=`) is still a write.
            let rest = ["||", "??", "&&"]
                .iter()
                .find_map(|operator| rest.strip_prefix(operator))
                .unwrap_or(rest);
            rest.strip_prefix('=')
                .is_some_and(|after| !after.starts_with('=') && !after.starts_with('>'))
        })
    })
}

/// `true` when `body` holds a [`REPLACEMENT_CALLS`] call whose second
/// argument is the string literal `name`. The spying calls do not count when
/// `spies_are_harmless`.
fn replacement_call_names_member(body: &str, name: &str, spies_are_harmless: bool) -> bool {
    REPLACEMENT_CALLS.iter().any(|word| {
        if spies_are_harmless && matches!(*word, "spyOn" | "method") {
            return false;
        }
        body.match_indices(word).any(|(idx, _)| {
            if body[..idx]
                .chars()
                .next_back()
                .is_some_and(is_javascript_identifier_char)
            {
                return false;
            }
            let Some(args) = body[idx + word.len()..].trim_start().strip_prefix('(') else {
                return false;
            };
            let Some(end) = balanced_close_offset(args) else {
                return false;
            };
            second_argument_literal(&args[..end]) == Some(name)
        })
    })
}

#[cfg(test)]
mod tests;

//! Override receivers the trait-default reading left unread (#17958).
//!
//! - A test double declared beside the test (`#[cfg(test)] mod tests {
//!   struct Fake; impl Shape for Fake { fn size(..) } }`) overrides the
//!   default in every build that runs the test, although its impl sits
//!   under a `cfg` attribute. [`compiled_with_test`] reads exactly that
//!   case: the only `cfg` attributes around the override are `#[cfg(test)]`
//!   on modules of the test's own file that also enclose the test.
//! - `let s = Fake; s.size(1)`: a local bound to the unit value of an
//!   overriding type, spelled by the type's own name.
//! - `let b = B::new(); let s = &b; s.size(1)`: a local that borrows or
//!   moves a local bound by a constructor the index declares to return the
//!   overriding type.
//!
//! Each reading only widens the set of calls known to run an override, so
//! it can only refuse credit for the default.

use super::{FunctionSummary, RustIndex, TestSummary, matching_open, mentions_let_of, parsed_fn};
use crate::analysis::facts::cfg_predicates;
use ra_ap_syntax::{AstNode, ast};

/// Any attribute text that mentions `cfg` (`cfg`, `cfg_attr`, or a mention
/// inside another attribute) counts as a possible gate: over-reading keeps
/// the earlier refusal, so it can only leave the default's credit as it was.
fn is_cfg(attr: &str) -> bool {
    attr.contains("cfg")
}

/// Whether `function`, an override that carries or sits under a `cfg`
/// attribute, is compiled whenever `test` is: both are in one file, and
/// every `cfg` attribute around the override is exactly `#[cfg(test)]` on a
/// module whose lines hold the test too.
pub(super) fn compiled_with_test(
    function: &FunctionSummary,
    test: &TestSummary,
    index: &RustIndex,
) -> bool {
    if function.file != test.file
        || function.attrs.iter().any(|attr| is_cfg(attr))
        || function.impl_attrs.iter().any(|attr| is_cfg(attr))
    {
        return false;
    }
    let Some(source) = index
        .files()
        .get(&function.file)
        .map(|facts| facts.data().source.clone())
    else {
        return false;
    };
    let Some(found) = parsed_fn(function, index) else {
        return false;
    };
    let line_of = |at: usize| {
        source
            .get(..at)
            .map_or(0, |prefix| prefix.matches('\n').count() + 1)
    };
    found.syntax().ancestors().all(|node| {
        let mut gates = node
            .children()
            .filter_map(ast::Attr::cast)
            .map(|attr| attr.syntax().text().to_string())
            .filter(|attr| is_cfg(attr))
            .peekable();
        if gates.peek().is_none() {
            return true;
        }
        let range = node.text_range();
        ast::Module::can_cast(node.kind())
            && gates.all(|attr| cfg_predicates::attribute_is_plain_test_gate(&attr))
            && line_of(usize::from(range.start())) <= test.start_line
            && test.end_line <= line_of(usize::from(range.end()))
    })
}

/// Whether `value`, the initializer a followed local ends at, is the unit
/// value of `ty` spelled by the type's name (`let s = Fake;`), with no
/// local of that name in `scope_body`.
pub(super) fn unit_value_of(value: &str, ty: &str, scope_body: &str) -> bool {
    value == ty && !mentions_let_of(scope_body, ty)
}

/// Whether `value` is one call `ty::name(..)` of an associated function the
/// index declares to return `ty` (`B::new()`), and nothing after it.
pub(super) fn constructed_by(value: &str, ty: &str, index: &RustIndex) -> bool {
    let Some(rest) = value
        .strip_prefix(ty)
        .and_then(|rest| rest.strip_prefix("::"))
    else {
        return false;
    };
    let Some(open) = rest.find('(') else {
        return false;
    };
    let name = &rest[..open];
    !name.is_empty()
        && name
            .chars()
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
        && rest.ends_with(')')
        && matching_open(rest.as_bytes(), rest.len() - 1, b'(', b')') == Some(open)
        && crate::analysis::classify::related_tests::associated_constructor_names_own_type(
            index, ty, name, None,
        )
}

//! #23400: a call of an inherent method whose name another type's method
//! shares, for a reader that establishes the receiver's type itself.
//!
//! `cap.over(5)` on a `Cap` the test builds runs `Cap::over`, whatever other
//! types call their methods. Only a trait's method may answer instead, so a
//! trait with a method of the name keeps the call unread: one the index holds
//! ([`inherent_entry_type_is_unambiguous`]) or one a file outside a narrowed
//! index may declare, where the test's file can import it
//! ([`imported_trait`]). A glob import inside the test may bring in another type of
//! the receiver's name, so it keeps the call unread as well.

use std::collections::BTreeSet;

use super::{
    FunctionSummary, RustIndex, inherent_entry_type_is_unambiguous, test_call_is_shadowed,
    test_call_is_shadowed_ignoring_uniqueness,
};
use crate::analysis::facts::TestSummary;
use crate::analysis::is_name_letter;
use crate::analysis::language::mask_rust_comments_and_strings;

mod imported_trait;

/// Whether the call of `method` at `line` of `test` may be another function's,
/// once its receiver is known to be a value of the method's own type.
pub(in crate::analysis::classify) fn typed_method_call_is_shadowed(
    index: &RustIndex,
    test: &TestSummary,
    method: &FunctionSummary,
    line: usize,
) -> bool {
    test_call_is_shadowed(index, test, &method.name, line)
        && (body_has_a_glob_import(&test.body)
            || !inherent_entry_type_is_unambiguous(index, method)
            || index
                .package_scope
                .as_deref()
                .is_some_and(|scope| scope.may_declare_in_trait(&method.name, index))
                && imported_trait::may_import_an_unread_trait(index, test)
            || test_call_is_shadowed_ignoring_uniqueness(
                index,
                test,
                &method.name,
                line,
                &BTreeSet::new(),
            ))
}

/// Whether `body` holds a `use` with a `*` in it.
fn body_has_a_glob_import(body: &str) -> bool {
    let is_word = |ch: char| ch == '_' || is_name_letter(ch);
    let body = mask_rust_comments_and_strings(body);
    body.match_indices("use").any(|(at, word)| {
        let rest = &body[at + word.len()..];
        !body[..at].ends_with(is_word)
            && !rest.starts_with(is_word)
            && rest
                .split(';')
                .next()
                .is_some_and(|import| import.contains('*'))
    })
}

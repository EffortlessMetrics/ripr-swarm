//! #23400: a call of an inherent method whose name another type's method
//! shares, for a reader that establishes the receiver's type itself.
//!
//! `cap.over(5)` on a `Cap` the test builds runs `Cap::over`, whatever other
//! types call their methods. Only a trait's method may answer instead, so a
//! trait with a method of the name keeps the call unread: one the index holds
//! ([`inherent_entry_type_is_unambiguous`]) or one a file outside a narrowed
//! index may declare, where the test's file can import it
//! ([`imported_trait`]).

use std::collections::BTreeSet;

use super::{
    FunctionSummary, RustIndex, inherent_entry_type_is_unambiguous, test_call_is_shadowed,
    test_call_is_shadowed_ignoring_uniqueness,
};
use crate::analysis::facts::TestSummary;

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
        && (!inherent_entry_type_is_unambiguous(index, method)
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

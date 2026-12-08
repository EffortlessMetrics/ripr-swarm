//! #17397: a receiver bound by one element of a flat tuple pattern.
//!
//! `let (s, _r) = bounded::<i32>(1); assert_eq!(s.force_send(1), Ok(None));`
//! types `s` the way `let s: Sender<i32> = ..` does, from the binding's own
//! tuple annotation or from the declared tuple return type of the bare free
//! function that builds it (the shared reading in
//! [`crate::analysis::classify::related_tests::tuple_receiver`]).
//!
//! It is read only when the plain `let` reader refuses the receiver, and
//! fails closed the same way: the name has no binding outside a `let`
//! ([`super::binds_outside_let`]), exactly one pattern in the test binds it
//! and that pattern is one `let`'s flat tuple pattern with no `else`. The
//! element's type name then goes through [`super::named_or_slice`], so every
//! import, rename and shadowing refusal a plain annotation meets applies here
//! too. A free function the test file imports from outside the workspace is
//! not the workspace declaration and types nothing.

use super::{ForeignImport, OwnerScope, ReceiverType, binds_outside_let, named_or_slice};
use crate::analysis::classify::related_tests::free_fn_tuple_element_type;
use crate::analysis::classify::related_tests::tuple_receiver::{
    bare_call_head, flat_tuple_position, tuple_type_element,
};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::{RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasName},
};

pub(super) fn tuple_receiver_type(
    test: &TestSummary,
    receiver: &str,
    test_source: Option<&str>,
    index: &RustIndex,
    imports_foreign: ForeignImport<'_>,
    owner: OwnerScope<'_>,
) -> Option<ReceiverType> {
    if binds_outside_let(&mask_comments_and_strings(&test.body), receiver) {
        return None;
    }
    let parse = parse_clean_source_file(&test.body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let unraw = |text: &str| text.trim_start_matches("r#").to_string();
    let mut bindings = function
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter(|pattern| {
            pattern
                .name()
                .is_some_and(|name| unraw(&name.text().to_string()) == unraw(receiver))
        });
    let (Some(pattern), None) = (bindings.next(), bindings.next()) else {
        return None;
    };
    let tuple = pattern.syntax().parent().and_then(ast::TuplePat::cast)?;
    let binding = tuple.syntax().parent().and_then(ast::LetStmt::cast)?;
    if binding.let_else().is_some() {
        return None;
    }
    let element = flat_tuple_position(&tuple, receiver)?;
    if let Some(annotation) = binding.ty() {
        let element = tuple_type_element(&annotation, element.0, element.1)?;
        return named_or_slice(
            &element.syntax().text().to_string(),
            test,
            test_source,
            index,
            imports_foreign,
            owner,
        );
    }
    let head = bare_call_head(&binding.initializer()?)?;
    if imports_foreign(&test.file, &head) {
        return None;
    }
    let element = free_fn_tuple_element_type(index, &head, element)?;
    named_or_slice(&element, test, test_source, index, imports_foreign, owner)
}

//! A method-entry call made inside a same-file assertion helper (#19010,
//! RIPR-SPEC-0159).
//!
//! `fn assert_match(req: &Req, v: u32) { assert!(req.matches(v)) }` carries
//! the call; the test only passes a value in. The facts pass
//! (`credit_same_file_assertion_helpers`) lends the call to the calling test
//! with its own line, outside the test's span. This module is the one place
//! that decides whether such a call's receiver is a value of the entry's impl
//! type: it is read in the helper's own body, never the test's, so a test
//! `let r = Req { .. }` cannot type a helper parameter that happens to share
//! its name.
//!
//! Fail closed, all of: the call lies in exactly one function of the test's
//! file; that function is a free, non-generic function defined once in the
//! file; and the test calls it by name in its own body. The receiver is then
//! typed by [`owner_pin::helper_receiver_named_type`]: a `let` the helper
//! binds only to the type's constructor, or a parameter declared exactly `T`,
//! `&T` or `&mut T` for a `T` that resolves, through the usual import, alias
//! and shadow checks, to the entry's impl type. A generic, `impl` or `dyn`
//! parameter, a foreign-crate type and an unresolved type decline.

use super::*;
use crate::analysis::facts::{CallFact, FunctionContainer, TestFact};

/// [`receivers_are_entry_type`] for the call fact `call` of `test`: a call on
/// a line of the test is typed from the test body as before; a call outside
/// the test's span is typed from the helper that holds it, or declines.
pub(in crate::analysis) fn receivers_are_entry_type_for_call(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    entry: &FunctionSummary,
    call: &CallFact,
) -> bool {
    if (test.start_line..=test.end_line).contains(&call.line) {
        return receivers_are_entry_type(index, test, entry, &call.text);
    }
    hosting_helper_for_call(index, test, call).is_some_and(|helper| {
        receivers_are_typed_by(
            index,
            &helper,
            entry,
            &call.text,
            super::super::owner_pin::helper_receiver_named_type,
            false,
        )
    })
}

/// The one same-file helper that holds `call` and that `test` calls directly,
/// read as a test-shaped fact so the owner-pin receiver reader applies.
pub(in crate::analysis) fn hosting_helper_for_call(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    call: &CallFact,
) -> Option<TestFact> {
    let mut holders = index.functions().iter().filter(|function| {
        function.file == test.file
            && function.start_line <= call.line
            && call.line <= function.end_line
    });
    let helper = holders.next()?;
    if holders.next().is_some()
        || (helper.start_line, &helper.name) == (test.start_line, &test.name)
        || helper.item.container != FunctionContainer::Free
        || is_generic_fn(&helper.body, &helper.name)
    {
        return None;
    }
    let defined_once = index
        .functions()
        .iter()
        .filter(|function| function.file == test.file && function.name == helper.name)
        .count()
        == 1;
    let test_calls_helper = test.calls.iter().any(|candidate| {
        candidate.name == helper.name && (test.start_line..=test.end_line).contains(&candidate.line)
    });
    (defined_once && test_calls_helper).then(|| function_as_test_fact(helper))
}

/// `function` read as a test-shaped fact, so that a reader of a test's names
/// reads the function's own body and scope.
pub(in crate::analysis) fn function_as_test_fact(function: &FunctionSummary) -> TestFact {
    TestFact {
        name: function.name.clone(),
        file: function.file.clone(),
        start_line: function.start_line,
        end_line: function.end_line,
        body: function.body.clone(),
        calls: function.calls.clone(),
        assertions: Vec::new(),
        literals: function.literals.clone(),
        attrs: function.attrs.clone(),
        nested_fn_names: function.nested_fn_names.clone(),
        let_bindings: function.let_bindings.clone(),
        generated: None,
    }
}

/// Whether the function declares generic parameters (`fn check<T: ..>(..)`):
/// its parameter types name no concrete type.
fn is_generic_fn(body: &str, name: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    masked
        .find(&format!("fn {name}"))
        .map(|at| masked[at + "fn ".len() + name.len()..].trim_start())
        .is_none_or(|rest| rest.starts_with('<'))
}

/// The names of `helper`'s parameters established as values of `self_type`
/// (#19010): declared exactly `T`, `&T` or `&mut T` for a `T` the helper's
/// file resolves to the entry's impl type, by the helper receiver reader.
pub(in crate::analysis) fn helper_typed_parameters(
    helper: &TestFact,
    entry: &FunctionSummary,
    self_type: &str,
    index: &RustIndex,
) -> std::collections::BTreeSet<String> {
    use ra_ap_syntax::{AstNode, ast, ast::HasName};
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&helper.body) else {
        return std::collections::BTreeSet::new();
    };
    let scope =
        super::super::owner_pin::OwnerScope::new(&entry.name, entry.start_line, &entry.file);
    parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
        .and_then(|function| function.param_list())
        .map(|list| {
            list.params()
                .filter_map(|param| match param.pat()? {
                    ast::Pat::IdentPat(pat) => Some(pat.name()?.text().to_string()),
                    _ => None,
                })
                .filter(|name| {
                    super::super::owner_pin::helper_receiver_named_type(helper, name, scope, index)
                        .as_deref()
                        == Some(self_type)
                })
                .collect()
        })
        .unwrap_or_default()
}

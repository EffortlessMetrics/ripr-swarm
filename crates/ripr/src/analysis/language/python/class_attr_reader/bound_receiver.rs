//! #18854: a related test observes a changed class attribute through a
//! reader method only when it reads that method on an instance of the
//! owner's class. `Cart().total()` reads another class's `total`, so a bare
//! `.total` token match let a test that never touches `Monthly.total` credit
//! a `Monthly.RATE` edit.
//!
//! A reader counts when the receiver before `.reader` is one of:
//!
//! - the class itself under a name the test imports from the owner's module
//!   (`Monthly.total()`, `rates.Monthly.total()`), or an inline construction
//!   of it (`Monthly().total()`, `Monthly(1).total`);
//! - a local the test binds exactly once, by plain assignment, to such a
//!   construction (`plan = Monthly()`, then `plan.total()` or a property
//!   read `plan.total`);
//! - a setup-hook or fixture receiver the shared Python relation reader
//!   already binds to the class (#9417, #9619), for a called reader.
//!
//! Anything else (an unrelated class, a factory call, an annotated or
//! rebound local) is not counted, which is the fail-closed direction: the
//! edit reads `weakly_exposed` instead of `exposed`.

use super::super::PythonOwner;
use super::super::PythonTest;
use super::super::related_tests::{
    assignment_count, binding_target_for_construction, body_calls_method_on_owner_bound_receiver,
    is_python_identifier_char, line_prefix_looks_like_comment_or_string, owner_class_locals,
    owner_method_bound_locals, text_binds_beyond_assignment,
};
use super::super::static_limits::python_callee_start_has_boundary;

/// Whether `test` reads `reader` (a method or property of the owner class)
/// on a receiver bound to the owner class.
pub(super) fn test_reads_reader_on_owner_instance(
    test: &PythonTest,
    owner: &PythonOwner,
    reader: &str,
) -> bool {
    let class = owner.name.as_str();
    let class_locals = owner_class_locals(test, owner, class);
    if class_locals
        .iter()
        .any(|local| body_calls_method_on_owner_bound_receiver(&test.body_text, local, reader))
        || !owner_method_bound_locals(test, owner, class, reader).is_empty()
    {
        return true;
    }
    // A property read (no call) on the class, an inline construction or a
    // once-bound local.
    let body = test.body_text.as_str();
    let bound = bound_locals(test, &class_locals);
    let needle = format!(".{reader}");
    body.match_indices(&needle).any(|(dot, _)| {
        let end = dot + needle.len();
        if body[end..]
            .chars()
            .next()
            .is_some_and(is_python_identifier_char)
            || line_prefix_looks_like_comment_or_string(body, dot)
        {
            return false;
        }
        let before = body[..dot].trim_end();
        let receiver = if before.ends_with(')') {
            inline_construct_callee(before)
        } else {
            let start = before
                .rfind(|ch: char| !(is_python_identifier_char(ch) || ch == '.'))
                .map_or(0, |at| at + 1);
            Some(&before[start..])
        };
        receiver.is_some_and(|receiver| {
            class_locals.iter().any(|local| local == receiver)
                || (!before.ends_with(')') && bound.iter().any(|local| local == receiver))
        })
    })
}

/// Locals bound exactly once, by plain assignment, to a construction of the
/// class under one of `class_locals`.
fn bound_locals(test: &PythonTest, class_locals: &[String]) -> Vec<String> {
    let body = test.body_text.as_str();
    let mut bound = Vec::new();
    for local in class_locals {
        let construct = format!("{local}(");
        for (at, _) in body.match_indices(&construct) {
            if !python_callee_start_has_boundary(body, at)
                || line_prefix_looks_like_comment_or_string(body, at)
            {
                continue;
            }
            if let Some(var) = binding_target_for_construction(body, at)
                && assignment_count(body, &var) == 1
                && !text_binds_beyond_assignment(body, &var)
                && !bound.contains(&var)
            {
                bound.push(var);
            }
        }
    }
    bound
}

/// The callee of the trailing call in `before` (`Monthly(1)` -> `Monthly`),
/// or `None` when the parentheses do not balance.
fn inline_construct_callee(before: &str) -> Option<&str> {
    let mut depth = 0i32;
    for (at, ch) in before.char_indices().rev() {
        match ch {
            ')' => depth += 1,
            '(' => {
                depth -= 1;
                if depth == 0 {
                    let head = &before[..at];
                    let start = head
                        .rfind(|ch: char| !(is_python_identifier_char(ch) || ch == '.'))
                        .map_or(0, |found| found + 1);
                    return Some(&head[start..]);
                }
            }
            _ => {}
        }
    }
    None
}

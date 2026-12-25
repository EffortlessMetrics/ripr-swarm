//! Runner-aware next step for a broad error oracle (#17576).
//!
//! A `broad_error` reading tells the user to pin the thrown error. The form
//! that pins it belongs to the runner whose assertion the related test uses:
//! Jest/Vitest `toThrow`, `node:assert` `throws` / `rejects`, or AVA
//! `t.throws` / `t.throwsAsync`. Naming Jest's `toThrow` in an AVA or
//! `node:test` suite points at an API the suite does not use.

use super::*;

/// The error-assertion family the related tests use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThrowsAdviceForm {
    /// Jest / Vitest `expect(...)` error matchers (`toThrow`, `rejects`).
    Jest,
    /// `node:assert` `throws` / `rejects`, imported or `t.assert` (node:test).
    NodeAssert,
    /// AVA `t.throws` / `t.throwsAsync`.
    Ava,
    /// Any other error assertion, or related tests that mix families.
    Other,
}

/// The family of one error assertion, or `None` for a non-error assertion.
fn assertion_form(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
) -> Option<ThrowsAdviceForm> {
    if !matches!(
        assertion.oracle_kind,
        OracleKind::BroadError | OracleKind::ExactErrorVariant
    ) {
        return None;
    }
    let imports = |module: &str| {
        test.imports_in_file
            .iter()
            .any(|import| import.source == module)
    };
    let rendered = assertion.rendered_call.as_deref();
    Some(match (assertion.matcher.as_str(), rendered) {
        // `expect(...)` matchers: `toThrow`, and a promoted rejection
        // equality (`expect(...).rejects.toBe("x")`).
        (matcher, None) if matcher.starts_with("to") => ThrowsAdviceForm::Jest,
        (matcher, Some(rendered))
            if matcher.starts_with("to") && rendered.starts_with("expect(...).rejects.") =>
        {
            ThrowsAdviceForm::Jest
        }
        ("throws" | "throwsAsync", Some(rendered))
            if imports("ava")
                && rendered
                    .split('(')
                    .next()
                    .is_some_and(|callee| callee.matches('.').count() == 1) =>
        {
            ThrowsAdviceForm::Ava
        }
        ("throws" | "rejects", Some(rendered))
            if rendered.contains(".assert.") || rendered.contains("[\"assert\"].") =>
        {
            ThrowsAdviceForm::NodeAssert
        }
        ("throws" | "rejects", Some(_))
            if !imports("chai") && NODE_ASSERT_MODULES.iter().any(|module| imports(module)) =>
        {
            ThrowsAdviceForm::NodeAssert
        }
        _ => ThrowsAdviceForm::Other,
    })
}

/// The one family every related error assertion shares; `Jest` when the
/// related tests hold none, and `Other` when they mix families.
pub(crate) fn throws_advice_form<'a>(
    tests: impl IntoIterator<Item = &'a TypeScriptTest>,
) -> ThrowsAdviceForm {
    let mut found = None;
    for test in tests {
        for form in test
            .assertions
            .iter()
            .filter_map(|assertion| assertion_form(test, assertion))
        {
            match found {
                None => found = Some(form),
                Some(seen) if seen == form => {}
                Some(_) => return ThrowsAdviceForm::Other,
            }
        }
    }
    found.unwrap_or(ThrowsAdviceForm::Jest)
}

/// Next step when the payload pins the change but its callback runs another
/// function (#19535).
pub(crate) fn payload_callback_mismatch_recommendation(
    owner_name: &str,
    form: ThrowsAdviceForm,
    discriminator: &str,
) -> String {
    let call_owner = match form {
        ThrowsAdviceForm::Jest => {
            format!(
                "assert the thrown error of a call of `{owner_name}` with `expect(() => {owner_name}(...)).toThrow(...)`"
            )
        }
        ThrowsAdviceForm::NodeAssert => format!(
            "assert the thrown error of a call of `{owner_name}` in the `assert.throws` / `assert.rejects` callback"
        ),
        ThrowsAdviceForm::Ava => format!(
            "assert the thrown error of a call of `{owner_name}` in the `t.throws` / `t.throwsAsync` callback"
        ),
        ThrowsAdviceForm::Other => {
            format!(
                "assert the thrown error of a call of `{owner_name}` in the related error assertion"
            )
        }
    };
    format!(
        "TypeScript preview advisory: the error assertion's callback does not call the edited function `{owner_name}`, so broad error evidence does not establish the missing check `{discriminator}`; {call_owner} and no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available."
    )
}

/// The next step for a `broad_error` oracle, in the runner's own form.
pub(crate) fn broad_error_recommendation(form: ThrowsAdviceForm, discriminator: &str) -> String {
    let pin = match form {
        ThrowsAdviceForm::Jest => {
            return weak_oracle_recommendation(&OracleKind::BroadError, discriminator, None);
        }
        ThrowsAdviceForm::NodeAssert => {
            "pass the exact expected error as the second argument of `assert.throws` / `assert.rejects` (an object such as `{ name, message }` with literal values, or a built-in error such as `new TypeError('<message>')`)"
        }
        ThrowsAdviceForm::Ava => {
            "give `t.throws` / `t.throwsAsync` an expectation object with the exact `message` literal (optionally with `instanceOf`)"
        }
        ThrowsAdviceForm::Other => {
            "pin the exact thrown error (its message, or its class and message) in the related error assertion"
        }
    };
    format!(
        "TypeScript preview advisory: broad error evidence does not establish the missing check `{discriminator}`; {pin} and no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available."
    )
}

/// The next step for a changed `throw` or rejection with no named missing
/// check. `checked` is the form of the related tests' error assertion, or
/// `None` when no related test checks an error.
pub(crate) fn error_path_recommendation(checked: Option<ThrowsAdviceForm>) -> String {
    let Some(form) = checked else {
        return "TypeScript preview advisory: add a test that makes the changed line run and asserts the exact error it throws or rejects with (for example `toThrow('<message>')`, after `rejects` for a promise); no actionable repair packet is emitted until the target shape is explicit.".to_string();
    };
    let pin = match form {
        ThrowsAdviceForm::Jest => "`toThrow('<message>')`, after `rejects` for a promise",
        ThrowsAdviceForm::NodeAssert => {
            "`assert.throws` / `assert.rejects` and the expected error as second argument"
        }
        ThrowsAdviceForm::Ava => {
            "`t.throws` / `t.throwsAsync` and the exact `message` in the expectation object"
        }
        ThrowsAdviceForm::Other => "the error assertion the related tests use",
    };
    format!(
        "TypeScript preview advisory: a related test already checks for an error, but ripr cannot tie it to the changed line; check by hand whether that test already notices this change, and only if it does not, add a test that makes the changed line run and asserts its exact error with {pin}. No actionable repair packet is emitted until the target shape is explicit."
    )
}

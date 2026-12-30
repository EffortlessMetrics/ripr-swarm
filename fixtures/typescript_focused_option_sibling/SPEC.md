# Fixture: typescript_focused_option_sibling

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #23031.

## Given

`build` returns its parameter in an array and a test asserts that array
exactly. The test file holds a second test registered with `{ only: true }`, so the runner skips the test that asserts. The edit doubles the returned element.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The one finding is not `exposed`: the suite cannot notice the edit.

## Must Not

- Read a focus written only as an option as no focus.
- Treat static exposure as a runtime execution result.

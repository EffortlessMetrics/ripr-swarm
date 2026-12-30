# Fixture: typescript_returned_array_push_generator_test

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #23031.

## Given

`build` returns its parameter in an array and a test asserts that array
exactly. The test callback is a generator, so the runner never runs its body. The edit doubles the returned element.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The one finding is not `exposed`: the suite cannot notice the edit.

## Must Not

- Treat a generator body as run by its registration.
- Treat static exposure as a runtime execution result.

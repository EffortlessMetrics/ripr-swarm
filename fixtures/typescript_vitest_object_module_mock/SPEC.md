# Fixture: typescript_vitest_object_module_mock

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #23031.

## Given

`build` returns its parameter in an array and a test asserts that array
exactly. The test file replaces the owner's module through `vitest.mock`, so the assertion reads the factory's value. The edit doubles the returned element.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The one finding is not `exposed`: the suite cannot notice the edit.

## Must Not

- Read the `vitest` object differently from `vi`.
- Treat static exposure as a runtime execution result.

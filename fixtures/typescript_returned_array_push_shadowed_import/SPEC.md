# Fixture: typescript_returned_array_push_shadowed_import

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #23031.

## Given

`build` returns its parameter in an array and a test asserts that array
exactly. The test body destructures a local named like the imported owner and asserts that local. The edit doubles the returned element.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The one finding is not `exposed`: the suite cannot notice the edit.

## Must Not

- Credit an assertion on a local that shadows the import.
- Treat static exposure as a runtime execution result.

# Fixture: typescript_returned_array_push_unentered

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20484.

## Given

`toPath` returns the array it pushes into. The changed push sits in the arm
for a segment that starts with `[`, and the only test passes `"a.b"`, which
never enters that arm.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The one side-effect finding is not `exposed`: the exact return assertion
passes on both versions.

## Must Not

- Credit the returned-array rule without evaluating the asserted input.
- Treat static exposure as a runtime execution result.

# Fixture: typescript_call_argument_field_workspace_callee

Spec: RIPR-SPEC-0098

Additional contract: #17554.

## Given

`describeLoad` passes an options literal to `send`, a function declared in the same file whose return value includes `options.headers.accept`, and returns that value. The edit changes the `headers` field of the literal, the same shape as the `fetch` case. The test asserts `expect(describeLoad("a")).toBe("/api/a application/json")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The field finding stays `exposed`: a call argument whose callee the file declares can reach the owner's return, so the #17554 call-argument limit does not apply. This control fails if the limit stops telling declared callees from unbound globals.

## Must Not

- Treat every call argument as unobserved by the owner's return.
- Infer a runtime mutation result from static evidence.

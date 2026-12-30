# Fixture: typescript_guard_throw_vitest_object

Spec: RIPR-SPEC-0027

Additional contract: RIPR-SPEC-0108; #23033.

## Given

The changed line replaces `throw new Error("no");` with
`throw new Error("nope");` behind the unchanged one-line guard
`if (id === "constructor")`. The only related test is a Vitest
test that expects `toThrow({ message: "no" })`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `weakly_exposed` finding. Vitest deep-compares the thrown `Error` with the
plain object, so the test fails on both versions.

## Must Not

- Read the object as Jest's message-only comparison.
- Infer a runtime mutation result from static evidence.

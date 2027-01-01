# Fixture: typescript_one_line_guard_throw_extended_matcher

Spec: RIPR-SPEC-0027

Additional contract: RIPR-SPEC-0108; #23033.

## Given

The changed line replaces `throw new Error("no");` with
`throw new Error("nope");` behind the unchanged one-line guard
`if (id === "constructor")`. The test file replaces
`toThrow` with `expect.extend`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `weakly_exposed` finding. The replaced matcher passes on both versions.

## Must Not

- Read a replaced matcher as the runner's own.
- Infer a runtime mutation result from static evidence.

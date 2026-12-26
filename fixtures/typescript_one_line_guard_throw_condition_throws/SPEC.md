# Fixture: typescript_one_line_guard_throw_condition_throws

Spec: RIPR-SPEC-0027

Additional contract: RIPR-SPEC-0108; #20478.

## Given

The changed line replaces `throw new RangeError("no");` with
`throw new TypeError("no");` behind the unchanged one-line guard
`if (o.x || id === "constructor")`. The only related test calls
`guard(null, "constructor")` and expects `TypeError`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `weakly_exposed` finding. Reading `null.x` in the condition throws a
`TypeError` before either `throw` runs, so the test passes on both versions.

## Must Not

- Read the class assertion as `exposed`.
- Infer a runtime mutation result from static evidence.

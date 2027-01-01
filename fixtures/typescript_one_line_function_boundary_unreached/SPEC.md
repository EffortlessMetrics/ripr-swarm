# Fixture: typescript_one_line_function_boundary_unreached

Spec: RIPR-SPEC-0027

Additional contract: #17361.

## Given

A function declared and closed on one line returns a comparison:
`export function f(a: number) { return a >= 1; }`. The comparison changes from
`>` to `>=`. The only test asserts `expect(f(5)).toBe(true)` with an
exact-value matcher, and `5` returns `true` under both comparisons.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is a predicate probe and is `weakly_exposed`, never `exposed`,
the same as the returned comparison written on its own line. The function's
closing brace on the same line does not turn the comparison into a return
value. The honesty corpus independently rejects promotion to `exposed`, even
if the golden report is regenerated.

## Must Not

- Credit an exact-value oracle at a non-boundary input as a discriminator for
  a changed comparison.
- Infer a runtime mutation result from static evidence.

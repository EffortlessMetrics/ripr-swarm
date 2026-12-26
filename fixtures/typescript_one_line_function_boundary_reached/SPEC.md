# Fixture: typescript_one_line_function_boundary_reached

Spec: RIPR-SPEC-0027

Additional contract: #17361.

## Given

The same one-line function as
`typescript_one_line_function_boundary_unreached`, with the comparison
changed from `>` to `>=`. The test asserts `expect(f(1)).toBe(true)`, and `1`
is the boundary input: `f(1)` is `false` under `>` and `true` under `>=`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is a predicate probe whose boundary input is reached by the
exact-value oracle, so the finding may be `exposed`. This is the positive
control for the unreached fixture: reading the one-line body as a predicate
does not stop a boundary test from being credited.

## Must Not

- Report the change as unseen when a test asserts the exact result at the
  boundary input.
- Infer a runtime mutation result from static evidence.

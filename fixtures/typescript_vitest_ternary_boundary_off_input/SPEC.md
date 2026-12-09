# Fixture: typescript_vitest_ternary_boundary_off_input

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0027 (boundary witness); #16325, #11442.

## Given

A Vitest test imports `discount` and asserts `expect(discount(6)).toBe(20)`.
The edit changes the conditional expression `years >= 5 ? 20 : 0` to
`years > 5 ? 20 : years === 5 ? 15 : 0`. `discount(6)` returns `20` on both
sides of the edit.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `weakly_exposed`. The test reaches the owner, but its input
`6` is not the changed boundary input `5`, so the assertion cannot tell the
edit apart.

This is the negative control for `typescript_vitest_ternary_boundary_whole_call`,
which asserts `discount(5)` and reads `exposed`.

## Must Not

- Credit an owner call whose input misses the changed boundary.
- Infer a runtime mutation result from static evidence.

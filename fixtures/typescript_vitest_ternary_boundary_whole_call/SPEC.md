# Fixture: typescript_vitest_ternary_boundary_whole_call

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0027 (boundary witness); #16325, #11442.

## Given

A Vitest test imports `discount` and asserts `expect(discount(5)).toBe(20)`.
The edit changes the conditional expression `years >= 5 ? 20 : 0` to
`years > 5 ? 20 : years === 5 ? 15 : 0`, so `discount(5)` returns `15` after
the change.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding reads `exposed`. The changed conditional gains a comparison
clause, so no single boundary names it (#11442). The asserted value is the
whole owner call with the literal input `5`, and the old and new `return`
evaluate to `20` and `15` there, so the strict `toBe(20)` fails on the
changed version (RIPR-SPEC-0243, rule 18 converse).

The sibling fixture `typescript_vitest_ternary_boundary_off_input` keeps the
same edit and asserts `discount(6)`, which returns `20` on both sides; that
finding stays `weakly_exposed`. The honesty corpus pins both classes.

## Must Not

- Report that no observed call supplies the changed boundary input when the
  whole owner call takes it.
- Infer a runtime mutation result from static evidence.

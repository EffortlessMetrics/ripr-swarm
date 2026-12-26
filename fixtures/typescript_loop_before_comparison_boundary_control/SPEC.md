# Fixture: typescript_loop_before_comparison_boundary_control

Spec: RIPR-SPEC-0246

Additional contract: RIPR-SPEC-0108; #21365.

## Given

`bulk(units, on)` in `src/m.ts` counts boxes in a loop over `units` and then
returns `units > 1000 && on`. The change turns `>` into `>=`.
The only test asserts `expect(bulk(1000)).toBe(false)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: 1000 is the input the two comparisons treat
differently (RIPR-SPEC-0246 rule 11, an input the edited
comparison treats alike).

The honesty corpus independently requires that credit.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:99edfe24 -> exposed
```

## Must Not

- Withdraw credit from a test at the boundary.
- Infer a runtime mutation result from static evidence.

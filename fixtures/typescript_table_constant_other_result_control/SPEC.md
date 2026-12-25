# Fixture: typescript_table_constant_other_result_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21502.

## Given

`half` in `src/m.ts` changes from `Math.floor(n / 2)` to
`Math.floor(n / 3)`.
The only test is an `it.each` over a table in a constant, holding the inputs 0 and 9.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: for 9 the versions give `4` and `3`, and the row
expects `3` (RIPR-SPEC-0243 Rule 11).

The honesty corpus independently requires that credit.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_m.ts:typescript_preview:614d3c07 -> exposed
```

## Must Not

- Withdraw credit from a table with a row that tells the versions apart.
- Infer a runtime mutation result from static evidence.

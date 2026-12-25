# Fixture: typescript_table_constant_same_result

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21502.

## Given

`half` in `src/m.ts` changes from `Math.floor(n / 2)` to
`Math.floor(n / 3)`.
The only test is an `it.each` over a table in a constant, holding the inputs 0 and 1.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: both versions give `0` for 0 and for 1, and
the constant does not hide the rows (RIPR-SPEC-0243 Rule 11).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is re-blessed.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:614d3c07 -> weakly_exposed
```

## Must Not

- Credit a table whose rows all give the same result on both versions.
- Infer a runtime mutation result from static evidence.

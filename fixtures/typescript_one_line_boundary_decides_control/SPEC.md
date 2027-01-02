# Fixture: typescript_one_line_boundary_decides_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20428.

## Given

`pick(x, enabled)` in `src/m.ts` is the one-line arrow function
`x > 5 && enabled`; the change makes the bound `x >= 5`.
The only related test asserts `expect(pick(5, true)).toBe(true)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: with `enabled` true the bound decides, and the
tested input is the bound. Positive control for
`typescript_one_line_boundary_other_clause`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_m.ts:typescript_preview:9461fb77 -> exposed
```

## Must Not

- Withdraw credit from a boundary input that decides the result.
- Infer a runtime mutation result from static evidence.

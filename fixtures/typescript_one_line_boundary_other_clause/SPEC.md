# Fixture: typescript_one_line_boundary_other_clause

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20428.

## Given

`pick(x, enabled)` in `src/m.ts` is the one-line arrow function
`x > 5 && enabled`; the change makes the bound `x >= 5`.
The only related test asserts `expect(pick(5, false)).toBe(false)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: `enabled` is `false` and decides the
result alone, so the old and the changed
function return the same value for the tested input (RIPR-SPEC-0243, a change
the tested inputs cannot show).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:9461fb77 -> weakly_exposed
```

## Must Not

- Credit a boundary input when the other clause decides the result.
- Infer a runtime mutation result from static evidence.

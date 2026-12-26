# Fixture: typescript_clause_boundary_other_clause_on

Spec: RIPR-SPEC-0027

Additional contract: #19510.

## Given

The same edit as `typescript_clause_boundary_other_clause_off`
(`x > 5 && enabled` to `x >= 5 && enabled`), but the Vitest test asserts
`pick(5, true)` is `"a"`. The other clause `enabled` holds at the call, so the
boundary input decides the result: `"b"` before the edit and `"a"` after.

## When

```bash
ripr check \
  --root fixtures/typescript_clause_boundary_other_clause_on/input \
  --diff fixtures/typescript_clause_boundary_other_clause_on/diff.patch \
  --mode fast
```

## Then

The finding reads `exposed`: a literal argument for the other clause is known
to hold, so the boundary input keeps its credit.

## Must Not

- Withhold credit when every other `&&` clause is known to hold.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_pick.ts:typescript_preview:2091610d -> exposed
```

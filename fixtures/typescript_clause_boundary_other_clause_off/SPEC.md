# Fixture: typescript_clause_boundary_other_clause_off

Spec: RIPR-SPEC-0027

Additional contract: #19510.

## Given

`pick(x, enabled)` returned `"a"` for `x > 5 && enabled` and now does so for
`x >= 5 && enabled`. The only related Vitest test asserts
`pick(5, false)` is `"b"` with the exact matcher `toBe`. The call puts the
boundary input `5` at the changed clause's operand, but `enabled` is `false`.

## When

```bash
ripr check \
  --root fixtures/typescript_clause_boundary_other_clause_off/input \
  --diff fixtures/typescript_clause_boundary_other_clause_off/diff.patch \
  --mode fast
```

## Then

Both versions return `"b"` for that call, so it cannot tell them apart. The
boundary witness credits a clause input only when every other `&&` clause is
statically known to hold at the call, so the finding is not `exposed`.

## Must Not

- Read `exposed` because the boundary input reached one clause while another
  clause kept it from deciding.
- Infer a runtime mutation result from static evidence.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_pick.ts:typescript_preview:2091610d -> weakly_exposed
```

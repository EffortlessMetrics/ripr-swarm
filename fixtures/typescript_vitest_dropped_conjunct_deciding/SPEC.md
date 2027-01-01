# Fixture: typescript_vitest_dropped_conjunct_deciding

Spec: RIPR-SPEC-0243

Rule: #16969 control (a dropped `&&` operand that a tested input decides keeps
its credit).

## Given

`canShip(paid, inStock)` returns `paid && inStock`. The related Vitest test
asserts `canShip(true, true)` is `true` and `canShip(true, false)` is `false`
with the exact matcher `toBe`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_vitest_dropped_conjunct_deciding/input \
  --diff fixtures/typescript_vitest_dropped_conjunct_deciding/diff.patch \
  --mode fast
```

## Then

The edit drops the conjunct `inStock`. On the tested input `canShip(true,
false)` the old expression is `false` and the new one `true`, so the exact
assertion fails on the edit. The literal evaluator shows that difference, and
the finding keeps `exposed`. Replacing that input with `canShip(false, true)`
(false on both versions) reads `weakly_exposed`.

## Must Not

- Lower the finding to `weakly_exposed` because the change is a dropped
  conjunct: a tested input decides it.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_order.ts:typescript_preview:f9e05fac -> exposed
```

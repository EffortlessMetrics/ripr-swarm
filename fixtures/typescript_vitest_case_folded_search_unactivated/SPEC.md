# Fixture: typescript_vitest_case_folded_search_unactivated

Spec: RIPR-SPEC-0243

Rule: #17589 (the #17417 activating input set is widened, not dropped).

## Given

`isKnown` adds `"beta"` to the list that `.includes(name.toLowerCase())`
searches. The related Vitest test asserts `isKnown("ALPHA")` is `true` and
`isKnown("gamma")` is `false` with the exact matcher `toBe`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_vitest_case_folded_search_unactivated/input \
  --diff fixtures/typescript_vitest_case_folded_search_unactivated/diff.patch \
  --mode fast
```

## Then

The argument folds case, so the activating inputs are those holding `beta` in
any case. Neither tested input does, and both return the same value on both
versions, so the suite passes on the edit. The finding reads `weakly_exposed`
and withholds the repair packet.

## Must Not

- Read `exposed` because an exact assertion reaches the owner.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_known.ts:typescript_preview:608ab5b3 -> weakly_exposed
```

# Fixture: typescript_vitest_prepended_index_search_shift

Spec: RIPR-SPEC-0243

Rule: #18678 (a leading element in an index-returning search shifts every
later position, so it is not an added input-conditional alternative).

## Given

`position` searches `["a"]` with `.indexOf(input)`. The edit prepends `"z"`,
so `position("a")` moves from `0` to `1`. The related Vitest test asserts
`position("a")` is `1` with the exact matcher `toBe`, beside
`position("b")`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_vitest_prepended_index_search_shift/input \
  --diff fixtures/typescript_vitest_prepended_index_search_shift/diff.patch \
  --mode fast
```

## Then

`position("a")` is `0` on the old version and `1` on the new one, so that
assertion fails on the edit although no test input holds `"z"`. The finding
keeps `exposed`.

## Must Not

- Lower the finding to `weakly_exposed` because the change adds an element
  that no tested input holds: the added element shifts the index an existing
  input returns.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_utils.ts:typescript_preview:e3f514c2 -> exposed
```

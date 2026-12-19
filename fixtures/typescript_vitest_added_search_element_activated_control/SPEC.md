# Fixture: typescript_vitest_added_search_element_activated_control

Spec: RIPR-SPEC-0243

Rule: #17417 (an added input-conditional alternative needs a tested input
that activates it).

## Given

The same `isRelative` edit as
`typescript_vitest_added_search_element_unactivated`: `".../"` is added to the
prefix list that `.some(...)` searches. The related Vitest test asserts
`isRelative(".../x")` is `true` with the exact matcher `toBe`, beside
`isRelative("./a")` and `isRelative("a")`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_vitest_added_search_element_activated_control/input \
  --diff fixtures/typescript_vitest_added_search_element_activated_control/diff.patch \
  --mode fast
```

## Then

`isRelative(".../x")` is `false` on the old version and `true` on the new one,
so that assertion fails on the edit. Its literal argument holds the added
element, and the finding keeps `exposed`.

## Must Not

- Lower the finding to `weakly_exposed` because the change adds an
  alternative: a tested input activates it.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_utils.ts:typescript_preview:d23aef0e -> exposed
```

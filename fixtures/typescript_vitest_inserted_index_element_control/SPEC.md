# Fixture: typescript_vitest_inserted_index_element_control

Spec: RIPR-SPEC-0243

Rule: #17589 (the #17417 added-alternative rule reads only shapes whose
activating input must hold the added text).

## Given

`position` changes `["a", "b"].indexOf(name)` to `["c", "a", "b"].indexOf(name)`.
The related Vitest test asserts `position("b")` is `1` with the exact matcher
`toBe`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_vitest_inserted_index_element_control/input \
  --diff fixtures/typescript_vitest_inserted_index_element_control/diff.patch \
  --mode fast
```

## Then

`position("b")` is `1` on the old version and `2` on the new one, so the
assertion fails on the edit although `"b"` does not hold `c`. An element
inserted before others shifts an index-returning search, so the rule reads
`indexOf`, `lastIndexOf`, `findIndex` and `findLastIndex` only for an element
appended at the end, and the finding keeps `exposed`.

## Must Not

- Lower the finding to `weakly_exposed` as an unactivated added
  alternative: the tested input changes the result without holding the added
  text.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_lookup.ts:typescript_preview:a095d4bf -> exposed
```

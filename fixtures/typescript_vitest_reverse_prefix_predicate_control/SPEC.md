# Fixture: typescript_vitest_reverse_prefix_predicate_control

Spec: RIPR-SPEC-0243

Rule: #17589 (the #17417 added-alternative rule reads only shapes whose
activating input must hold the added text).

## Given

`isKnownPrefix` adds `".../"` to the list that
`.some((prefix) => prefix.startsWith(start))` searches. The related Vitest test
asserts `isKnownPrefix("...")` is `false` with the exact matcher `toBe`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_vitest_reverse_prefix_predicate_control/input \
  --diff fixtures/typescript_vitest_reverse_prefix_predicate_control/diff.patch \
  --mode fast
```

## Then

`isKnownPrefix("...")` is `false` on the old version and `true` on the new
one, because the added element starts with the input. The predicate tests the
element against the input, not the input against the element, so an input
need not hold `.../` to activate it. The rule reads only predicates of the form
`s.startsWith(p)`, `s.endsWith(p)`, `s.includes(p)` and `p === s`, and the
finding keeps `exposed`.

## Must Not

- Lower the finding to `weakly_exposed` as an unactivated added
  alternative: the tested input changes the result without holding the added
  text.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_prefix.ts:typescript_preview:b3799615 -> exposed
```

# Fixture: typescript_vitest_loose_equality_predicate_control

Spec: RIPR-SPEC-0243

Rule: #17589 (the #17417 added-alternative rule reads only shapes whose
activating input must hold the added text).

## Given

`isKnownFlag` adds `"01"` to the list that
`.some((flag) => flag == value)` searches. The related Vitest test asserts
`isKnownFlag(true)` is `false` with the exact matcher `toBe`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_vitest_loose_equality_predicate_control/input \
  --diff fixtures/typescript_vitest_loose_equality_predicate_control/diff.patch \
  --mode fast
```

## Then

`isKnownFlag(true)` is `false` on the old version and `true` on the new one,
because loose `==` coerces `"01"` and `true` to the number `1`. The input does
not hold `01` but activates the added element, so the rule reads only strict
`===` predicates and the finding keeps `exposed`.

## Must Not

- Lower the finding to `weakly_exposed` as an unactivated added
  alternative: the tested input changes the result without holding the added
  text.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_flag.ts:typescript_preview:9042406a -> exposed
```

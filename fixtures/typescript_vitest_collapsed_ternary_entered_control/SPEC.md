# Fixture: typescript_vitest_collapsed_ternary_entered_control

Spec: RIPR-SPEC-0243

Rule: #17759 (a conditional collapsed to one arm needs a tested input that
selects the removed arm).

## Given

The same `joinProto(input, proto?)` and the same collapse. The Vitest test also
asserts `joinProto("b", "pre-")` is `"pre-b"`, a call that passes a truthy `proto`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_vitest_collapsed_ternary_entered_control/input \
  --diff fixtures/typescript_vitest_collapsed_ternary_entered_control/diff.patch \
  --mode fast
```

## Then

The call with `proto` set enters the removed arm and returns `"pre-b"` on the old
version and `"b"` on the edit, so the exact assertion tells the versions apart.
The finding keeps `exposed`: the rule only withholds credit.

## Must Not

- Lose `exposed` when a tested call selects the removed arm and the arms differ.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_join.ts:typescript_preview:87e56ed3 -> exposed
```

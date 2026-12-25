# Fixture: typescript_vitest_collapsed_ternary_unentered

Spec: RIPR-SPEC-0243

Rule: #17759 (a conditional collapsed to one arm needs a tested input that
selects the removed arm).

## Given

`joinProto(input, proto?)` returned `proto ? proto + input : input`. The only
related Vitest test asserts `joinProto("//a")` is `"//a"` and `joinProto("b")`
is `"b"`, both with the exact matcher `toBe`, and never passes `proto`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_vitest_collapsed_ternary_unentered/input \
  --diff fixtures/typescript_vitest_collapsed_ternary_unentered/diff.patch \
  --mode fast
```

## Then

The edit collapses the conditional to its false arm. No tested call passes a
truthy `proto`, so none enters the removed arm `proto + input` and the suite
passes on the edit, as it did on the real unjs/ufo `parseURL` (#17759). Only a
call with a truthy `proto` tells the versions apart. The finding reads
`weakly_exposed` and names the condition. Before #17759 the exact oracle
reaching the owner was credited `exposed`.

## Must Not

- Read `exposed` because an exact assertion reaches the owner on inputs that
  never select the removed arm.
- Name `return value == input` as the missing check (#20257): the related test
  already asserts it.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_join.ts:typescript_preview:87e56ed3 -> weakly_exposed
```

# Fixture: typescript_returned_field_same_length

Spec: RIPR-SPEC-0243

Rule: 24 (#21734: a projection of a changed field of the returned object
literal that is the same for the old and the new value does not witness the
change).

## Given

`make()` returns `{ label: 'yes', n: 1 }`. The only related Vitest test
asserts `expect(make().label.length).toBe(3)`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_returned_field_same_length/input \
  --diff fixtures/typescript_returned_field_same_length/diff.patch \
  --mode fast
```

## Then

The edit changes `label: 'yes'` to `label: 'yep'`. Both strings have length 3,
so the assertion reads the same value before and after. The finding reads
`weakly_exposed`, not `exposed`.

## Must Not

- Read `exposed` because the asserted expression names the owner call.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_m.ts:typescript_preview:695e464d -> weakly_exposed
```

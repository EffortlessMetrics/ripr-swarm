# Fixture: typescript_vitest_dropped_conjunct_undecided

Spec: RIPR-SPEC-0243

Rule: #16969 (a dropped `&&` / `||` operand needs a tested input on which it
decides the result).

## Given

`isTyped(p)` returns `ArrayBuffer.isView(p) && !(p instanceof DataView)`. The
only related Vitest test asserts `isTyped(new Uint8Array())` is `true` and
`isTyped([])` is `false`, both with the exact matcher `toBe`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_vitest_dropped_conjunct_undecided/input \
  --diff fixtures/typescript_vitest_dropped_conjunct_undecided/diff.patch \
  --mode fast
```

## Then

The edit drops the conjunct `!(p instanceof DataView)`. Both tested inputs give
the same result on both versions (`Uint8Array` is a view and not a `DataView`;
`[]` is not a view), so the suite passes on the edit, as it did on the real
superjson `isTypedArray` (#16969). Only a `DataView` input tells the versions
apart. The finding reads `weakly_exposed` and names the dropped conjunct.
Before #16969 the exact oracle reaching the owner was credited `exposed`.

## Must Not

- Read `exposed` because an exact assertion reaches the owner with a `true`
  and a `false` result.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_is.ts:typescript_preview:88b87158 -> weakly_exposed
```

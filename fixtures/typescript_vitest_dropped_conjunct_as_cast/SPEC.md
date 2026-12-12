# Fixture: typescript_vitest_dropped_conjunct_as_cast

Spec: RIPR-SPEC-0243

Rule: #18980 (type-only syntax on the kept operand does not hide a dropped
`&&` / `||` operand; #16969 still needs a tested input on which the dropped
operand decides the result).

## Given

`validate(id)` returns `typeof id === 'string' && REGEX.test(id)`. The only
related Vitest test asserts `validate('abcd')` is `true` and `validate('zzzz')`,
`validate(123)` and `validate(null)` are `false`, all with the exact matcher
`toBe`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_vitest_dropped_conjunct_as_cast/input \
  --diff fixtures/typescript_vitest_dropped_conjunct_as_cast/diff.patch \
  --mode fast
```

## Then

The edit drops the conjunct `typeof id === 'string'` and writes the kept
operand as `REGEX.test(id as string)`. The cast has no runtime effect. Every
tested input gives the same result on both versions (`RegExp.prototype.test`
converts `123` and `null` to strings that do not match), so the suite passes
on the edit, as it did on uuidjs/uuid `validate` (#18980). Only a non-string
whose string form matches, such as `new String('abcd')`, tells the versions
apart. The finding reads `weakly_exposed` and names the dropped conjunct, the
same as the edit without `as string`.

## Must Not

- Read `exposed` because the `as string` cast makes the edit look like more
  than a dropped operand.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_validate.ts:typescript_preview:7e700227 -> weakly_exposed
```

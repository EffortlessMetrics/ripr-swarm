# Fixture: ts_equality_old_literal

Spec: RIPR-SPEC-0243

Rule: 24 (#19028: an equality with a literal that answers alike for the old and
the new returned literal does not witness the change).

## Given

`ten()` is a function whose only statement is `return 10;`. The only related
test asserts `expect, it } from "vitest";
expect(ten() === 10).toBe(false);`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/ts_equality_old_literal/input \
  --diff fixtures/ts_equality_old_literal/diff.patch \
  --mode fast
```

## Then

The edit changes `return 10;` to `return 12;`. `ten() === 10` is `true` before
and `false` after, so the assertion separates the two values and the finding
reads `exposed`.

## Must Not

- Lower this finding because the assertion compares a comparison with `false`.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_ten.ts:typescript_preview:445c18b3 -> exposed
```

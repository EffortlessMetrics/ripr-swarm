# Fixture: ts_equality_same_answer_literal

Spec: RIPR-SPEC-0243

Rule: 24 (#19028: an equality with a literal that answers alike for the old and
the new returned literal does not witness the change).

## Given

`ten()` is a function whose only statement is `return 10;`. The only related
test asserts `expect, it } from "vitest";
expect(ten() === 5).toBe(false);`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/ts_equality_same_answer_literal/input \
  --diff fixtures/ts_equality_same_answer_literal/diff.patch \
  --mode fast
```

## Then

The edit changes `return 10;` to `return 12;`. `ten() === 5` is `false` for both
values, so the assertion cannot tell them apart and the finding does not read
`exposed`. It reads `infection_unknown`, the class a changed literal return has
when no assertion is confirmed to observe it.

## Must Not

- Read `exposed` because the asserted expression names the owner call.
- Lower `ts_equality_old_literal`, where the literal is the old value; that
  fixture is the control.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_ten.ts:typescript_preview:445c18b3 -> infection_unknown
```

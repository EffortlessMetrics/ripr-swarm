# Fixture: typescript_boolean_projection_exact_control

Spec: RIPR-SPEC-0243

## Given

The same `read` change as `typescript_boolean_projection_strict_equal`, tested by
`assert.strictEqual(read({ a: 1 }, "a"), 2)`. The assertion compares the owner
value itself, so it fails on the old return value (1) and passes on the new (2).

## When

`cargo xtask fixtures typescript_boolean_projection_exact_control` runs the
production CLI.

## Then

Exactly one `return_value` finding at `src/read.ts:3` for `read` is `exposed`,
with an `exact_value` / `strong` oracle on the related test.

The expected class per finding (read independently of the golden, `check-fixture-contracts`, #12928):

```expected-classes
probe:src_read.ts:typescript_preview:46c1b090 -> exposed
```

## Must Not

- Demote an exact comparison on the owner value because a boolean-projection
  rule exists for `true` / `false` expectations.

# Fixture: typescript_boolean_projection_strict_equal

Spec: RIPR-SPEC-0243

## Given

`read` changes `return info.value;` to `return info.value + 1;`. The Node test
asserts `assert.strictEqual(read({ a: 1 }, "a") > 0, true)`. The expected `true`
pins the comparison, not the owner value: any positive value satisfies it, so the
test passes before and after the change (#18871).

## When

`cargo xtask fixtures typescript_boolean_projection_strict_equal` runs the
production CLI.

## Then

Exactly one `return_value` finding at `src/read.ts:3` for `read` is
`weakly_exposed`. Reach stays `yes`, with one directly related test whose oracle
is `relational_check` / `weak`, not `exact_value`. The independent honesty corpus
pins the class and count without deriving them from this golden.

The expected class per finding (read independently of the golden, `check-fixture-contracts`, #12928):

```expected-classes
probe:src_read.ts:typescript_preview:46c1b090 -> weakly_exposed
```

## Must Not

- Read a relational or truthiness projection compared with `true` / `false` as
  an exact-value check on the owner value.
- Change the exact comparison control, `typescript_boolean_projection_exact_control`.
- Change value-family credit, relation ranking, or runtime authority.

# Fixture: rust_return_value_inline_tail_if_arm_crate_qualified_rebound_binding

Spec: RIPR-SPEC-0443

Owner: analysis-fixtures

Issue: #16968

## Given

The same edit as `rust_return_value_inline_tail_if_arm_crate_qualified`:
the then-arm of a one-line tail `if` changes from `2` to `3`. Each test
binds the owner's crate-qualified result on the changed arm, then gives the
binding another value before the assertion: a destructuring assignment
`(got,) = (3,)`, `got.clone_from(&3)`, or a `for got in [3u32]` loop that
shadows it. Every assertion compares the test's own `3`, so each passes on
the old code and on the new.

## When

```bash
cargo xtask fixtures rust_return_value_inline_tail_if_arm_crate_qualified_rebound_binding
```

## Then

The `return_value` finding on the changed arm stays below `exposed`: a
compared binding that may be rebound is not read through its initializer.

## Must Not

- Promote the finding to `exposed` because the binding's initializer calls
  the owner on the changed arm.

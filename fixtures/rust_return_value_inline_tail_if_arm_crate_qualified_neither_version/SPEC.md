# Fixture: rust_return_value_inline_tail_if_arm_crate_qualified_neither_version

Spec: RIPR-SPEC-0443

Owner: analysis-fixtures

Issue: #16968

## Given

The same edit as `rust_return_value_inline_tail_if_arm_crate_qualified`:
the then-arm of a one-line tail `if` changes from `2` to `3`. The only test
pins the owner through the package's own library path on an input that takes
the changed arm, but at a value neither version returns there:
`inline_arm_qualified_neither_fixture::digit_tier(50) == 7`. It fails on the
old code and on the new, so it cannot tell them apart.

## When

```bash
cargo xtask fixtures rust_return_value_inline_tail_if_arm_crate_qualified_neither_version
```

## Then

The `return_value` finding on the changed arm stays below `exposed`: the
pinned value is neither version's result on the changed arm.

## Must Not

- Promote the finding to `exposed` because the crate-qualified call reaches
  the changed arm.

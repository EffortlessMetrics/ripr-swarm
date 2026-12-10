# Fixture: rust_return_value_inline_tail_if_arm_crate_qualified_bare_namesake

Spec: RIPR-SPEC-0443

Owner: analysis-fixtures

Issue: #16968

## Given

The same edit as `rust_return_value_inline_tail_if_arm_crate_qualified`:
the then-arm of a one-line tail `if` changes from `2` to `3`. The test calls
the owner through the package's own library path on an input that takes the
other arm, then pins `digit_tier(50) == 3` through a bare call. That bare
name is a file-level `const digit_tier: fn(u32) -> u32` that always returns
`3`, so the assertion passes on the old code and on the new.

## When

```bash
cargo xtask fixtures rust_return_value_inline_tail_if_arm_crate_qualified_bare_namesake
```

## Then

The `return_value` finding on the changed arm stays below `exposed`: the
compared call does not spell the crate path, and a qualified call elsewhere
in the test does not make it the owner.

## Must Not

- Promote the finding to `exposed` because another statement calls the
  owner through the crate path.

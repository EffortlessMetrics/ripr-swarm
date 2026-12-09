# Fixture: rust_return_value_inline_tail_if_arm_crate_qualified_other_branch

Spec: RIPR-SPEC-0443

Owner: analysis-fixtures

Issue: #16968

## Given

The same edit as `rust_return_value_inline_tail_if_arm_crate_qualified`:
the then-arm of a one-line tail `if` changes from `2` to `3`. The only test
pins the owner through the package's own library path with a one-digit input,
`inline_arm_qualified_other_fixture::digit_tier(5) == 1`, which takes the
unchanged else-arm. It passes on the old code and on the new.

## When

```bash
cargo xtask fixtures rust_return_value_inline_tail_if_arm_crate_qualified_other_branch
```

## Then

The `return_value` finding on the changed arm stays `weakly_exposed`: the
pinned call never takes the changed arm.

## Must Not

- Promote the finding to `exposed` because a crate-qualified exact assertion
  pins the owner's result.

# Fixture: rust_return_value_inline_tail_if_arm_crate_qualified

Spec: RIPR-SPEC-0443

Owner: analysis-fixtures

Issue: #16968

## Given

`digit_tier` ends in a one-line tail `if`, and the edit changes the then-arm
value from `2` to `3`: `if n > 9 { 2 } else { 1 }` becomes
`if n > 9 { 3 } else { 1 }`. The only test is an integration test with no
`use` that pins the owner through the package's own library path:
`inline_arm_qualified_fixture::digit_tier(50) == 2`, which takes the changed
arm, and `digit_tier(5) == 1`, which takes the other. The first assertion
fails on the new code.

## When

```bash
cargo xtask fixtures rust_return_value_inline_tail_if_arm_crate_qualified
```

## Then

The `return_value` finding on the changed arm reads `exposed`, as the same
edit does when rustfmt puts each arm on a line of its own: the own-crate path
is read as the bare owner call, the call's literal argument runs the owner
into the changed arm, and the pinned `2` is the old version's result there.

## Must Not

- Read the change as `weakly_exposed` only because the arm shares its line
  with the condition and the test spells the owner through its crate path.

# Fixture: rust_owner_named_like_its_method

Spec: RIPR-SPEC-0094

Issue: #20336

## Given

`max(a: &[u32])` returns `a.iter().copied().max().unwrap_or(0)`, and the
edit changes the fallback to `unwrap_or(1)`. The unit test asserts
`max(&sample()) == 9`, where `sample()` returns `vec![3, 9]`: the input is not
empty, so the fallback never runs.

Executed separately with `cargo test` (not a claim of this analysis): the
test passes on the tree before the edit and on the tree after it.

## When

Run `cargo xtask fixtures rust_owner_named_like_its_method`.

## Then

The asserted call's head `max(` names the function under test, not the
changed expression's `.max()` call, so it confirms nothing about the changed
line. The `return_value` finding reads `weakly_exposed`, as it does when the
same function is named `largest`.

## Must Not

- Read `exposed` because the owner's own name matches a method name in its
  changed return expression.

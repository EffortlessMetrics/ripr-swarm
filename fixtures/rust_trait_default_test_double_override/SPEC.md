# Fixture: rust_trait_default_test_double_override

Spec: RIPR-SPEC-0001

Issue: #17958

## Given

`Shape::size` is a trait default. The edit turns `n > 100` into `n >= 100`
in the default body. The test module declares `struct Fake` with an
`impl Shape for Fake` that defines its own `size`, binds `let s = Fake;` and
asserts `s.size(100) == 1` and `s.size(101) == 2`, so every call runs the
test double's `size`.

Executed separately with `cargo test` (not a claim of this analysis): the
test passes on the tree before the edit and on the tree after it.

## When

Run `cargo xtask fixtures rust_trait_default_test_double_override`.

## Then

No call is read as a call of the default, so the test is related by name
only. The single predicate finding reads `reachable_unrevealed`.

```expected-classes
probe:src_lib.rs:predicate:4f7aeea1 -> reachable_unrevealed
```

## Must Not

- Credit the changed default through a receiver whose impl, declared in the
  test's own `#[cfg(test)]` module, overrides the method.

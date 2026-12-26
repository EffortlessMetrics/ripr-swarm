# Fixture: rust_trait_default_kept_by_receiver

Spec: RIPR-SPEC-0001

Issue: #17958

## Given

`Shape::size` is a trait default. The edit turns `n > 100` into `n >= 100`
in the default body. `impl Shape for B` overrides `size`; `impl Shape for A`
does not. The test asserts `A.size(100) == 1` and `A.size(101) == 2`, so
every call runs the default.

Executed separately with `cargo test` (not a claim of this analysis): the
test passes on the tree before the edit and fails on the tree after it.

## When

Run `cargo xtask fixtures rust_trait_default_kept_by_receiver`.

## Then

The call is a direct owner call and the single predicate finding reads
`exposed`.

```expected-classes
probe:src_lib.rs:predicate:4f7aeea1 -> weakly_exposed
```

History-sync join (#17712): the joined tree carries the public
oracle-identity rule, which withholds `exposed` here until the asserted
value's identity is resolved. The block records the joined reading; the
intended reading above is restored by #17712.

## Must Not

- Refuse a receiver whose type keeps the default because another type of
  the trait overrides it.

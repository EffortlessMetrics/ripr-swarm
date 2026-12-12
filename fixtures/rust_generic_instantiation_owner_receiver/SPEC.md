# Fixture: rust_generic_instantiation_owner_receiver

Spec: RIPR-SPEC-0001

Issue: #17959

## Given

`impl W<u8>` and `impl W<u16>` each define `size`. The edit turns `n > 100`
into `n >= 100` in the `W<u8>` method. The test asserts `W(1u8).size(100) == 1`
and `W(1u8).size(101) == 2`: the suffixed literal in the field declared as
the type parameter writes the owner's instantiation.

Executed separately with `cargo test` (not a claim of this analysis): the
test passes on the tree before the edit and fails on the tree after it.

## When

Run `cargo xtask fixtures rust_generic_instantiation_owner_receiver`.

## Then

The receiver is the owner's instantiation, so the call is a direct owner
call and the single predicate finding reads `exposed`.

```expected-classes
probe:src_lib.rs:predicate:4ba46201 -> weakly_exposed
```

History-sync join (#17712): the joined tree carries the public
oracle-identity rule, which withholds `exposed` here until the asserted
value's identity is resolved. The block records the joined reading; the
intended reading above is restored by #17712.

## Must Not

- Refuse a receiver written as the owner's own instantiation because a
  sibling instantiation defines the same method.

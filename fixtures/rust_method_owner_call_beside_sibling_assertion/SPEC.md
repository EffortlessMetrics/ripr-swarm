# Fixture: rust_method_owner_call_beside_sibling_assertion

Spec: RIPR-SPEC-0001

Issue: #17712

## Given

`impl W<u8>` and `impl W<u16>` each define `size`. The edit turns `n > 100`
into `n >= 100` in the `W<u8>` method. The test calls `w.size(100)` on a
`W<u8>` and drops the result, then asserts `W(1u16).size(100) == 1`: the
compared value comes from the sibling instantiation's method.

Executed separately with `cargo test` (not a claim of this analysis): the
test passes on the tree before the edit and on the tree after it.

## When

Run `cargo xtask fixtures rust_method_owner_call_beside_sibling_assertion`.

## Then

The dropped call relates the test to the owner, and the exact assertion is a
strong oracle, but no compared operand of that assertion is a call on the
owner's receiver. The oracle carries no sink identity, so the single
predicate finding reads `weakly_exposed`.

```expected-classes
probe:src_lib.rs:predicate:4ba46201 -> weakly_exposed
```

## Must Not

- Read `exposed` because a call on the owner's receiver sits beside an
  assertion that compares another receiver's value.

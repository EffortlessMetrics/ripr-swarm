# Fixture: rust_moved_threshold_returned_comparison_at_new_bound (false-exposed guard: a returned comparison's moved threshold with no asserted separating input)

Spec: RIPR-SPEC-0186

Owner: analysis-fixtures

Issue: #19799

## Given

The diff moves the returned comparison `score >= 70` to `score >= 71`. One
test asserts the owner on both sides of the new threshold:

```rust
assert_eq!(ok(69), false);
assert_eq!(ok(71), true);
```

`score == 70` is the only input the old and the new line treat differently,
and no test calls `ok(70)`. Both assertions hold on the old and on the new
source.

## When

`ripr check` analyzes the diff.

## Then

Both findings read `weakly_exposed`. The `return_value` finding pairs as its
predicate view (#16114), and that view reads the moved threshold's boundary
at the separating input (#19067), so the exact assertion on `ok(71)` is not
paired as the boundary call.

```expected-classes
probe:src_lib.rs:predicate:77aa6a14 -> weakly_exposed
probe:src_lib.rs:return_value:fce3835a -> weakly_exposed
```

## Must Not

- Pair the exact assertion on a call at the new threshold as the boundary
  call of a returned comparison whose threshold moved.
- Lose `exposed` when a test asserts the separating input
  (`rust_moved_threshold_returned_comparison_separating_control`).
- Claim a runtime outcome; this is static evidence only.

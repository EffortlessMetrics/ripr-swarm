# Fixture: rust_moved_threshold_returned_comparison_separating_control (control: the separating input is asserted exactly)

Spec: RIPR-SPEC-0186

Owner: analysis-fixtures

Issue: #19799

## Given

The diff moves the returned comparison `score >= 70` to `score >= 71`. One
test asserts the owner at the separating input:

```rust
assert_eq!(ok(70), false);
assert_eq!(ok(71), true);
```

`ok(70)` is `true` on the old line and `false` on the new one, so the test
fails on the old source.

## When

`ripr check` analyzes the diff.

## Then

Both findings read `exposed`: the exact assertion sits on the call at the
separating input.

```expected-classes
probe:src_lib.rs:predicate:77aa6a14 -> exposed
probe:src_lib.rs:return_value:fce3835a -> exposed
```

## Must Not

- Lose `exposed` for a returned comparison whose moved threshold is asserted
  at its separating input.
- Claim a runtime outcome; this is static evidence only.

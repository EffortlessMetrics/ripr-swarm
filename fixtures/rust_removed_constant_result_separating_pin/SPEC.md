# Fixture: rust_removed_constant_result_separating_pin

Spec: RIPR-SPEC-0197

## Given

Issue #21011, the credited twin of `rust_removed_constant_result_agreeing_pin`. A second
test expects a result the replaced constant `0` cannot give:

```rust
assert_eq!(total(&[7]), 7);
```

That test fails on the old version.

## When

The exact diff is analyzed.

## Then

The `return_value` finding stays `exposed`.

```expected-classes
probe:src_lib.rs:return_value:e62f701a -> exposed
```

## Must Not

- Withhold credit when one related test expects another value.
- Use mutation-runtime outcome vocabulary.

Refs #21011.

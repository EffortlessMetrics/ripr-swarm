# Fixture: rust_removed_constant_result_agreeing_pin

Spec: RIPR-SPEC-0197

## Given

Issue #21011. The diff changes the last line of `total` from `0` to `out`, and
the only test expects the old constant:

```rust
assert_eq!(total(&[]), 0);
```

The test passes on both versions.

## When

The exact diff is analyzed.

## Then

The `return_value` finding reads `weakly_exposed`. The missing check names the
constant `0` that the replaced line returned, and the next step asks for an
input whose result differs from it.

```expected-classes
probe:src_lib.rs:return_value:e62f701a -> weakly_exposed
```

## Must Not

- Read an assertion that both versions satisfy as noticing the change.
- Use mutation-runtime outcome vocabulary.

Refs #21011.

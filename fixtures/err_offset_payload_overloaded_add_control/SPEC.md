# Fixture: err_offset_payload_overloaded_add_control

Spec: RIPR-SPEC-0197

## Given

Issue #15274, the overloaded-operator control for
`err_offset_payload_exact_pin`. `Cart::add` changes
`return Err(CartError::Full(Score(self.items.len()) + 1));` to `+ 2`, but
`Score` implements `Add<usize>` with an output capped at `3`. The related test
pins the whole owner result:

```rust
assert_eq!(cart.add(4), Err(CartError::Full(3)));
```

Both versions return `Full(3)` for a three-item cart, so the pin passes on
both.

## When

```bash
cargo xtask fixtures err_offset_payload_overloaded_add_control
```

## Then

The core `Score(self.items.len())` is a constructor, not a term whose
primitive integer type the owner declares, so the `+` in the payload may not
be built-in integer arithmetic. The offset witness stays a candidate and both
findings stay `weakly_exposed`.

```expected-classes
probe:src_lib.rs:error_path:3eb53ad7 -> weakly_exposed
probe:src_lib.rs:return_value:3d8c1a7b -> weakly_exposed
```

## Must Not

- Complete the offset witness through an operator the workspace may overload
  (this fixture read `exposed` at ad57c030, before the core had to be a
  primitive integer).
- Use mutation-runtime outcome vocabulary.

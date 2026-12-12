# Fixture: err_offset_payload_add_variant_exact_pin

Spec: RIPR-SPEC-0197

## Given

Issue #15274, review breadth case on PR #17209. `Cart::add` changes
`return Err(CartError::Full(self.items.len() + 1));` to `+ 2`, and the same
file declares an unrelated `pub enum Op { Add, Sub }`. The related test pins
the whole owner result on a full cart:

```rust
assert_eq!(cart.add(4), Err(CartError::Full(5)));
```

## When

```bash
cargo xtask fixtures err_offset_payload_add_variant_exact_pin
```

## Then

`self.items` is declared `Vec<u32>`, so `self.items.len()` is a `usize` and
the `+` is built-in arithmetic whatever else the workspace names `Add`. The
offset moves the payload, the pin observes it, and both findings read
`exposed`.

```expected-classes
probe:src_lib.rs:error_path:c3dee0c2 -> exposed
probe:src_lib.rs:return_value:8570d3fc -> exposed
```

## Must Not

- Withhold the offset witness because an enum variant is named `Add` (this
  fixture read `weakly_exposed` at 72b94f99).
- Use mutation-runtime outcome vocabulary.

# Fixture: guard_return_literal_crate_qualified_tail_input_control

Spec: RIPR-SPEC-0443

Owner: analysis-fixtures

Issue: #15274

## Given

The guard `return 10;` in `capped` changes to `return 11;`; the tail returns
the parameter `n`:

```rust
pub fn capped(n: u32) -> u32 {
    if n > 3 {
        return 11;
    }
    n
}
```

The test pins the owner through the crate path on an input that takes the
tail, not the guard:

```rust
assert_eq!(guard_return_literal_crate_qualified_tail_input_control_fixture::capped(2), 2);
```

## When

```bash
cargo xtask fixtures guard_return_literal_crate_qualified_tail_input_control
```

## Then

Both versions return `2` for `2`, so the pin cannot tell them apart and the
finding stays `weakly_exposed`.

```expected-classes
probe:src_lib.rs:return_value:cdc1d08d -> weakly_exposed
```

## Must Not

- Credit a crate-qualified pin whose input never reaches the changed guard.
- Use mutation-runtime outcome vocabulary.

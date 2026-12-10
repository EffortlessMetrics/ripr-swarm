# Fixture: guard_return_literal_crate_qualified_rebound_binding_control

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

The test stores the crate-qualified call in a `mut` binding, overwrites it,
and asserts the overwritten value:

```rust
let mut got = guard_return_literal_crate_qualified_rebound_binding_control_fixture::capped(4);
got = 11;
assert_eq!(got, 11);
```

## When

```bash
cargo xtask fixtures guard_return_literal_crate_qualified_rebound_binding_control
```

## Then

The asserted value no longer comes from the owner, so the pin is not read
and the finding stays `weakly_exposed`.

```expected-classes
probe:src_lib.rs:return_value:cdc1d08d -> weakly_exposed
```

## Must Not

- Credit a binding the test rewrites before the assertion.
- Use mutation-runtime outcome vocabulary.

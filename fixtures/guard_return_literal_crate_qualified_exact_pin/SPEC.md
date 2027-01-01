# Fixture: guard_return_literal_crate_qualified_exact_pin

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

The integration test pins the owner through the package's own library path,
with no `use`, on an input that takes the guard:

```rust
assert_eq!(guard_return_literal_crate_qualified_exact_pin_fixture::capped(4), 11);
```

## When

```bash
cargo xtask fixtures guard_return_literal_crate_qualified_exact_pin
```

## Then

The closed guard pin runs both versions on `4`: the old owner returns `10`,
the new one `11`, so the pin tells them apart and the `return_value` finding
is `exposed`, as the same pin spelled `capped(4)` after a `use` already is
(`guard_return_literal_parameter_tail_exact_pin`).

```expected-classes
probe:src_lib.rs:return_value:cdc1d08d -> exposed
```

## Must Not

- Leave the finding `weakly_exposed` only because the call spells the crate path.
- Use mutation-runtime outcome vocabulary.

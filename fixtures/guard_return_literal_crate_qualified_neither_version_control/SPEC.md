# Fixture: guard_return_literal_crate_qualified_neither_version_control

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

The test pins the guard input through the crate path but expects a value
neither version returns:

```rust
assert_eq!(guard_return_literal_crate_qualified_neither_version_control_fixture::capped(4), 12);
```

## When

```bash
cargo xtask fixtures guard_return_literal_crate_qualified_neither_version_control
```

## Then

The old owner returns `10` and the new one `11`; `12` matches neither, so the
closed reader refuses the pin and the finding stays `weakly_exposed`.

```expected-classes
probe:src_lib.rs:return_value:cdc1d08d -> weakly_exposed
```

## Must Not

- Credit an equality whose expected value is not one of the two versions' results.
- Use mutation-runtime outcome vocabulary.

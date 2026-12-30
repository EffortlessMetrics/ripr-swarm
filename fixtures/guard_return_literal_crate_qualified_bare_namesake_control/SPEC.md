# Fixture: guard_return_literal_crate_qualified_bare_namesake_control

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

The test calls the owner through the crate path on a tail input, then pins
a bare `capped(4) == 11`. That bare name is a file-level
`const capped: fn(u32) -> u32` that always returns `11`:

```rust
let _ = guard_return_literal_crate_qualified_bare_namesake_control_fixture::capped(2);
assert_eq!(capped(4), 11);
```

## When

```bash
cargo xtask fixtures guard_return_literal_crate_qualified_bare_namesake_control
```

## Then

The compared call does not spell the crate path, and a qualified call
elsewhere in the test does not make the namesake the owner, so the finding
stays `weakly_exposed`.

```expected-classes
probe:src_lib.rs:return_value:cdc1d08d -> weakly_exposed
```

## Must Not

- Promote the finding because another statement calls the owner through the crate path.
- Use mutation-runtime outcome vocabulary.

# Fixture: rust_multi_line_err_payload_sibling_pin

Spec: RIPR-SPEC-0106

Owner: analysis-fixtures

Issue: #18602

## Given

`pay` returns `Err(PayError::Code(7))` for `amount > 1000`, written by
rustfmt over three lines so the payload sits on its own line. The diff
changes only that payload line to `PayError::Code(8),`. The only test pins
the sibling variant on another branch:

```rust
assert!(matches!(pay(0), Err(PayError::Other)));
```

`cargo test` passes on both versions.

## When

`cargo xtask fixtures rust_multi_line_err_payload_sibling_pin` runs the public
diff analyzer.

## Then

The changed line binds its variant through the enclosing `Err(..)`
construction, as the one-line `return Err(PayError::Code(8));` does, so the
`PayError::Other` pin shares only the enum qualifier and does not confirm the
change. The finding stays below `exposed`.

```expected-classes
probe:src_lib.rs:error_path:42f56271 -> reachable_unrevealed
```

## Must Not

- Read `exposed` through the sibling-variant pin (main `2b7f2112` did).
- Use mutation-runtime outcome vocabulary.

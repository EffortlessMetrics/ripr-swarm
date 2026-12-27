# Fixture: unindexed_call_proximity_oracle_control

Spec: RIPR-SPEC-0240

## Given

Issue #17469, from a real cargo-mutants mutant on bytesize. `Size::eb` changes
`Size(size * 1_000_000)` to `Size(size + 1_000_000)`. The only test that
calls `eb` compares it with `<`:

```rust
assert!(Size::kb(1) < Size::eb(1));
```

That relational check passes on both versions. Same-file tests that never
call `eb` hold exact assertions, and two of them also call code ripr does not
index: a derived `Size::default()`, and std `iter`, `map` and `sum`.

## When

```bash
cargo xtask fixtures unindexed_call_proximity_oracle_control
```

## Then

No trait method leads to `eb`, so std or derived code called by an unindexed
name cannot run it. The same-file tests stay unrelated proximity: their exact
assertions are listed as `no_call_path` and supply no oracle, and the finding
stays `weakly_exposed` on the relational check.

```expected-classes
probe:src_lib.rs:return_value:b1d23f57 -> weakly_exposed
```

## Must Not

- Credit an exact assertion from a test that never calls the owner because
  that test calls `default`, `iter` or another unindexed name.
- Use mutation-runtime outcome vocabulary.

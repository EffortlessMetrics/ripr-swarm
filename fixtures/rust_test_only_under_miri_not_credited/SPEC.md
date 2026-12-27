# Fixture: rust_test_only_under_miri_not_credited

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0240
Issue: #17332

## Given

`scale` changes from `x * 2` to `x * 3`. Its only test carries `#[cfg(miri)]`, so `cargo test` compiles
no test at all and is green on both trees.

## When

```bash
cargo xtask fixtures rust_test_only_under_miri_not_credited
```

## Then

The finding is not `exposed`: no test of an ordinary run calls `scale`.

`rust_test_ignored_under_miri_exposed` is the other half of the pair.

Expected class (checked against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.rs:return_value:fe9f0c0d -> no_static_path
```

## Must Not

- Credit an assertion that `cargo test` never compiles.

# Fixture: rust_test_ignored_under_miri_exposed

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0240
Issue: #17332

## Given

`scale` changes from `x * 2` to `x * 3`. Its test carries `#[cfg_attr(miri, ignore)]` and asserts
`scale(3) == 9`. `cargo test` runs it: it fails on the old tree and passes on the new one.

## When

```bash
cargo xtask fixtures rust_test_ignored_under_miri_exposed
```

## Then

The finding reads `exposed`. Only the Miri interpreter sets `miri`, so the attribute adds nothing to an
ordinary test run.

`rust_test_only_under_miri_not_credited` is the other half of the pair.

Expected class (checked against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.rs:return_value:fe9f0c0d -> exposed
```

## Must Not

- Withhold credit because the attribute could ignore the test.
- Claim from static evidence that the test catches the change.

# Fixture: rust_cfg_twin_effect_default_twin_exposed

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0197
Issue: #20366

## Given

`push_twice` has two twins, `cfg(not(feature = "fast"))` and `cfg(feature = "fast")`. Nothing in the manifest
enables `fast`, so a default `cargo test` compiles the first twin. The diff deletes one `values.push(x);` from
that `not(feature = "fast")` twin. The integration test asserts `values == vec![4, 4]` after
`push_twice(&mut values, 4)`.

The authored crate compiles. Its one test passes on the old tree and fails on the new tree (`cargo test` on
both), so the test tells the two apart.

## When

```bash
cargo xtask fixtures rust_cfg_twin_effect_default_twin_exposed
```

## Then

The `call_deletion` and `side_effect` findings on the deleted call read `exposed`: the package's features
settle the gate, so the changed twin is the one the test runs (#17464).

`rust_cfg_twin_effect_feature_twin_not_credited` is the other half of the pair.

Expected classes (checked against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.rs:call_deletion:8b517213 -> exposed
probe:src_lib.rs:side_effect:a6111068 -> exposed
```

## Must Not

- Withhold the credit because the function has a `cfg` twin the default build provably leaves out.
- Claim a runtime mutation outcome from static evidence.

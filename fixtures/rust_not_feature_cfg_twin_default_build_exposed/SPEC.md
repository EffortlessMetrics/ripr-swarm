# Fixture: rust_not_feature_cfg_twin_default_build_exposed

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0001
Issue: #17464

## Given

`cfg_limit` has two twins: one under `#[cfg(feature = "extra")]` returning `200` and one under
`#[cfg(not(feature = "extra"))]`, whose returned constant changes from `100` to `101`. The manifest declares
`extra = []` and `default = []`, so a default `cargo test` compiles the changed twin. The integration test
asserts `cfg_limit() == 101`.

The authored crate compiles. Its one test fails on the old tree and passes on the new tree (`cargo test`
on both), so the test does tell the two apart.

## When

```bash
cargo xtask fixtures rust_not_feature_cfg_twin_default_build_exposed
```

## Then

The `return_value` finding reads `exposed`, with `cfg_limit_default` as a direct owner call: nothing in the
tree may enable `extra`, so the exact assertion observes the changed twin.

`rust_not_feature_cfg_twin_feature_in_default_not_credited` is the other half of the pair.

Expected class (checked against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.rs:return_value:ebcaf93c -> exposed
```

## Must Not

- Abstain with `propagation_unknown` when no manifest entry can enable the feature.
- Claim from static evidence that the test catches the change.

# Fixture: rust_cfg_twin_effect_feature_twin_not_credited

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0197
Issue: #20366

## Given

`push_twice` has two twins, `cfg(not(feature = "fast"))` and `cfg(feature = "fast")`. Nothing in the manifest
enables `fast`, so a default `cargo test` compiles the first twin. The diff deletes one `values.push(x);` from
the `feature = "fast"` twin. The integration test asserts `values == vec![4, 4]` after `push_twice(&mut values, 4)`.

The authored crate compiles. Its one test passes on the old tree and on the new tree (`cargo test` on
both): the changed twin is not in the test build.

## When

```bash
cargo xtask fixtures rust_cfg_twin_effect_feature_twin_not_credited
```

## Then

The `call_deletion` and `side_effect` findings on the deleted call read `propagation_unknown`
(`cfg_gated_owner`): a `cfg` gate may compile the changed function out for the twin the test runs.

`rust_cfg_twin_effect_default_twin_exposed` is the other half of the pair.

Expected classes (checked against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.rs:call_deletion:c3c58280 -> propagation_unknown
probe:src_lib.rs:side_effect:27687ee4 -> propagation_unknown
```

## Must Not

- Read either finding `exposed` because a test calls a function with the changed twin's name.
- Claim from static evidence that the test catches the change.

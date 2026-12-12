# Fixture: rust_not_feature_cfg_twin_feature_in_default_not_credited

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0001
Issue: #17464

## Given

`cfg_limit` has the same two twins and the same change to the `not(feature = "extra")` twin, but the manifest
declares `default = ["extra"]`. A default `cargo test` compiles the `feature = "extra"` twin, so the changed
code is not built. The integration test asserts `cfg_limit() == 200`.

The authored crate compiles. Its one test passes on the old tree and on the new tree (`cargo test` on
both), so the test does not tell the two apart.

## When

```bash
cargo xtask fixtures rust_not_feature_cfg_twin_feature_in_default_not_credited
```

## Then

The `return_value` finding stays below `weakly_exposed` or at it (it reads `infection_unknown` today): the
default build does not compile the changed twin.

`rust_not_feature_cfg_twin_default_build_exposed` is the other half of the pair.

Expected class (checked against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.rs:return_value:ebcaf93c -> infection_unknown
```

## Must Not

- Read the finding `exposed` because a test calls a function with the changed twin's name.
- Claim from static evidence that the test catches the change.

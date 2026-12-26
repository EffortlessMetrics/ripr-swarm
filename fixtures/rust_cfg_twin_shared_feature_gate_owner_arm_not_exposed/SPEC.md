# Fixture: rust_cfg_twin_shared_feature_gate_owner_arm_not_exposed

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0001
Issue: #20729

## Given

`backend::threshold` has two twins, one under `#[cfg(unix)]` and one under `#[cfg(not(unix))]`, inside a
module gated by `#[cfg(feature = "backend")]`. The predicate of the `not(unix)` twin changes from `n >= 10`
to `n > 10`. The manifest declares `backend = []` and `default = []`, and the integration test asserts
`threshold(10) == 1` and `threshold(9) == 0`.

The authored crate compiles with `--features backend`; a default build has no `backend` module. On a Unix
host its one test passes on the old tree and on the new tree (`cargo test --features backend` on both): that
build compiles the `unix` twin, so the test does not tell the two apart.

## When

```bash
cargo xtask fixtures rust_cfg_twin_shared_feature_gate_owner_arm_not_exposed
```

## Then

The `predicate` finding stays below `exposed` (it reads `infection_unknown` today). The feature gate on the
module is shared by both twins: it rules the `unix` twin out of a default build, and the changed twin with
it, so nothing shows that a test's build compiles the changed arm. The `unix` twin stays a rival and the
call does not settle on the changed one.

`rust_not_feature_cfg_twin_default_build_exposed` is the positive control: there the changed twin is
compiled into the default build and the other twin is not.

Expected class (checked against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.rs:predicate:195a3b11 -> infection_unknown
```

## Must Not

- Read the finding `exposed` because the other twin is compiled out by a gate the changed twin shares.
- Claim from static evidence that the test catches the change.

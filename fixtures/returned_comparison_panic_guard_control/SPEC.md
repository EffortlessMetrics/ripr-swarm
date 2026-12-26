# Fixture: returned_comparison_panic_guard_control

Spec: RIPR-SPEC-0186

Owner: analysis-fixtures

Issue: #20216

## Given

The diff changes `gate` from `>` to `>=`, the whole tail of a `-> bool`
owner. `boundary` leaves the process with success before its guard on
`gate(10)` runs, its guard on `gate(9)` passes on both versions, and `far`
pins `gate(100) == true`.

Reverting `>=` to `>` fails no test. This is the control for
`returned_comparison_panic_guard`.

These tests are intentional analyzed fixture input, governed by the existing
`fixtures/**` source-input policy.

## When

```bash
cargo xtask fixtures returned_comparison_panic_guard_control
```

## Then

Both findings read `weakly_exposed` with `same_test_pairing_missing`: no
guard that separates the two versions is known to run. The honesty corpus
prohibits promotion.

```expected-classes
probe:src_lib.rs:predicate:fa1d51d0 -> weakly_exposed
probe:src_lib.rs:return_value:c71d52af -> weakly_exposed
```

## Must Not

- Credit a panic guard a process exit can precede.
- Credit a guard whose input reads the same in both versions.
- Claim runtime adequacy.

# Fixture: rust_match_arm_rebound_assert_eq

Spec: RIPR-SPEC-0229

## Given

A module-local `macro_rules! assert_eq` executes `price_cents(Size::Medium)` and discards the expected value. The test spells assertions on `Small` and `Large`. Both pass with either price for `Large`.

## When

The changed match arm returns 500 in place of 501 for `Size::Large`.

## Then

The diff report includes the changed match arm and identifies the assertion macro binding that prevents the test from comparing the two prices.

## Must Not

The changed `Large` arm must not read `exposed` through either replacement macro invocation.

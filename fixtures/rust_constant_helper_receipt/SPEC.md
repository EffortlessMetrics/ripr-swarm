# Fixture: rust_constant_helper_receipt

Spec: RIPR-SPEC-0094

## Given

The test receives stock, then calls a test-local helper that constructs a receipt
with a literal remaining count. It compares that receipt with the same count.

## When

The production method refreshes the inventory's low-stock flag after receiving
stock.

## Then

The test still passes if the refresh is removed. Its receipt never reads the
flag, so the whole-object equality leaves the effect unconfirmed.

```expected-classes
probe:src_lib.rs:call_deletion:a3bf6290 -> weakly_exposed
```

## Must Not

A helper call alone cannot establish that a literal receipt carries inventory
state. A helper that returns the observed flag in the receipt is a distinct
control.

# Fixture: rust_effect_receipt_before_handoff

Spec: RIPR-SPEC-0094

## Given

The receipt records the remaining stock. A later helper reads the independent
low-stock flag through a shared reference to the inventory.

## When

The change makes receiving stock update the low-stock flag.

## Then

The whole-receipt equality leaves observation of the changed effect unconfirmed.
Removing the refresh preserves the receipt tested here.

```expected-classes
probe:src_lib.rs:call_deletion:a3bf6290 -> weakly_exposed
```

## Must Not

A shared-reference call cannot give an already-computed receipt credit for
observing a flag the receipt never reads.

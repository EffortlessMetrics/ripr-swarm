# Fixture: rust_boolean_getter_refresh

Spec: RIPR-SPEC-0094

## Given

Stock and the low-stock flag both begin at their derived defaults. The test receives five units and asserts the flag through the inventory's shared getter.

## When

Receiving stock calls a private method that sets the flag when the updated stock is below ten.

## Then

The assertion reads true. Deleting the refresh leaves the flag false and makes the same assertion fail.

```expected-classes
probe:src_lib.rs:call_deletion:a3bf6290 -> exposed
```

## Must Not

A read before the refresh, a read from another or replaced receiver, and an input at or above ten retain their existing classifications.

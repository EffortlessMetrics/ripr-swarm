# Fixture: rust_effect_derived_clone_receipt

Spec: RIPR-SPEC-0094

## Given

The inventory derives Clone and holds stock and a low-stock flag. A by-value
helper receives its clone, adds one unit when that flag is set, and returns the
inventory. The test replaces the original with the returned inventory and
compares its stock receipt.

## When

Receiving five units refreshes the low-stock flag.

## Then

The tested receipt contains six units. Removing the refresh leaves five units
and fails the comparison.

```expected-classes
probe:src_lib.rs:call_deletion:a3bf6290 -> weakly_exposed
```

History-sync join (#17712): the joined tree carries the public
oracle-identity rule, which withholds `exposed` here until the asserted
value's identity is resolved. The block records the joined reading; the
intended reading above is restored by #17712.

## Must Not

A custom clone that discards the original state, a receipt captured before the
helper, or an unrelated receipt field supplies no such observation.

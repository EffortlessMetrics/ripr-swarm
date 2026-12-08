# Fixture: settled_chain_return_unsettled_pin_control

Spec: RIPR-SPEC-0197

## Given

Issue #17328 negative control. The owner and diff match
`settled_chain_return_exact_pin`: a new `bool` method whose whole tail is
`self.major >= 1 && self.pre.is_empty()`. The related test pins the owner's
value only at `false`:

```rust
let v = Version::new(0);
assert_eq!(v.is_stable(), false);
```

## When

```bash
cargo xtask fixtures settled_chain_return_unsettled_pin_control
```

## Then

A call of an `&&` chain may return `false` from its first operand alone, so
this pin does not show that `self.pre.is_empty()` ran on the pinned call.
The settled-chain pin (RIPR-SPEC-0197 short-circuit tails, item 6) refuses
it and the `return_value` finding stays `weakly_exposed`.

```expected-classes
probe:src_lib.rs:predicate:58cd1a88 -> infection_unknown
probe:src_lib.rs:return_value:7b521813 -> weakly_exposed
```

## Must Not

- Promote the `return_value` finding to `exposed` from a pin at the chain's
  unsettled value.
- Use mutation-runtime outcome vocabulary.

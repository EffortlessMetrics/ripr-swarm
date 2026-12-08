# Fixture: settled_chain_return_exact_pin

Spec: RIPR-SPEC-0197

## Given

Issue #17328. The diff adds a `bool` method whose whole tail is one `&&`
chain over a field comparison and a method call:

```rust
pub fn is_stable(&self) -> bool {
    self.major >= 1 && self.pre.is_empty()
}
```

The related test binds the receiver and pins the owner's own return value
at the chain's settled value:

```rust
let v = Version::new(1);
assert_eq!(v.is_stable(), true);
```

## When

```bash
cargo xtask fixtures settled_chain_return_exact_pin
```

## Then

`&&` cannot be overloaded, so a call of `is_stable` returns `true` only after
evaluating both operands. The exact pin of the call's value at `true`
therefore observes the changed tail on that call (RIPR-SPEC-0197 short-circuit
tails, item 6), and the `return_value` finding reads `exposed`. Whether the
pinned input also separates the old and new values stays the infection
stage's question.

```expected-classes
probe:src_lib.rs:predicate:58cd1a88 -> infection_unknown
probe:src_lib.rs:return_value:7b521813 -> exposed
```

## Must Not

- Stay `weakly_exposed` with "no assertion text references this probe's
  changed expression" when the asserted operand is the owner call itself.
- Use mutation-runtime outcome vocabulary.

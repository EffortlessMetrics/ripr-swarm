# Fixture: unwrap_or_tail_receiver_exact_pin

Spec: RIPR-SPEC-0197

## Given

Issue #17345 (A). `increment` returns `from_usize(current + 1).unwrap_or(current)`,
and the diff changes the receiver to `from_usize(current + 2)`. The related
integration test pins the whole return value:

```rust
assert_eq!(unwrap_or_tail_receiver_exact_pin::increment(3), 5);
```

`from_usize(5)` is `Some(5)` on the change, and `from_usize(4)` is `Some(4)`
on the baseline, so the test passes now and would fail on the old code.

## When

The exact diff is analyzed.

## Then

The receiver of `.unwrap_or(..)` is evaluated on every input and its `Some`
payload is returned unchanged, as with `.unwrap()`. The exact owner pin
observes the changed return value, and the finding reads `exposed`.

## Must Not

- Offer a test stub or a "test gap" headline for a change an exact
  assertion already pins.
- Use mutation-runtime outcome vocabulary.

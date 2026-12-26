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

The pinned `5` is not the fallback's value for the call (`3`), so a passing
test took the `Some` path, where the receiver's changed payload is the
returned value. The exact owner pin observes it, and the finding reads
`exposed`. A pin equal to the fallback value stays weak
(`unwrap_or_tail_fallback_input_control`).

## Must Not

- Offer a test stub or a "test gap" headline for a change an exact
  assertion already pins.
- Use mutation-runtime outcome vocabulary.

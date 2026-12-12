# Fixture: owner_pin_collapsing_step_before_fallback_control

Spec: RIPR-SPEC-0197

## Given

Issue #17872, the `unwrap_or` form that #17413 credits. `increment`'s whole
body is one tail, and the diff changes the argument of the inner call from
`current + 1` to `current + 2`:

```rust
from_usize(current + 2).max(Some(9)).unwrap_or(0)
```

`from_usize` returns `None` for a value of 10 or more. The related test pins
the result at a large input, with a value that is not the fallback:

```rust
assert_eq!(increment(100), 9);
```

Both versions hand `max` a `None`, so that test passes on the code before
and after the diff.

## When

The exact diff is analyzed.

## Then

The pinned `9` differs from the fallback `0`, so the receiver reaches the
pin (#17345). The changed part still sits inside a `max` call that the
both-versions fold does not evaluate, so the exact pin is not read as
observing the change. The `return_value` finding reads `weakly_exposed`.
This is a static reading of the source, not a run of the test.

```expected-classes
probe:src_lib.rs:return_value:64e501a2 -> weakly_exposed
```

## Must Not

- Read a pin that avoids the fallback as observing a changed part that a
  `max`, `min`, saturating or similar step can collapse to one value.
- Use mutation-runtime outcome vocabulary.

Refs #17872, #17413.

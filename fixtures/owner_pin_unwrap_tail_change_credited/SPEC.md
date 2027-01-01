# Fixture: owner_pin_unwrap_tail_change_credited

Spec: RIPR-SPEC-0197

## Given

Issue #17872, the credited twin of
`owner_pin_collapsing_step_masks_change_control`. The same owner without the
`max` step:

```rust
from_usize(current + 2).unwrap()
```

The diff changes `current + 1` to `current + 2`, and the related test pins
the result:

```rust
assert_eq!(increment(3), 5);
```

## When

The exact diff is analyzed.

## Then

No collapsing step stands between the changed part and the tail's value, so
the exact pin keeps its reading and the `return_value` finding reads
`exposed`.

```expected-classes
probe:src_lib.rs:return_value:b1a7287a -> exposed
```

## Must Not

- Withhold the exact pin's credit from a changed tail with no collapsing
  step around the change.
- Use mutation-runtime outcome vocabulary.

Refs #17872.

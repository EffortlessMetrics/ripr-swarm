# Fixture: match_arm_tuple_field_scrutinee_other_arm_control

Spec: RIPR-SPEC-0229

## Given

Issue #17419 (step 4), control for `match_arm_tuple_field_scrutinee_selected`.
The same arm value changes, but the related test passes tuples whose second
entries are both `Some`, which the earlier `(Some(x), Some(y))` arm takes on
both versions:

```rust
assert_eq!(match_arm_tuple_field_scrutinee_other_arm_control::carry_hint((3, Some(2)), (0, Some(4))), Some(8));
```

## When

The exact diff is analyzed.

## Then

The projected input `(Some(2), Some(4))` selects the earlier arm, so the
changed arm stays unconfirmed. Every finding stays `weakly_exposed`, and the
match-arm findings name the observed projected input.

```expected-classes
probe:src_lib.rs:match_arm:82cb66a0 -> weakly_exposed
probe:src_lib.rs:match_arm:382c08bc -> weakly_exposed
probe:src_lib.rs:return_value:9d8ff592 -> weakly_exposed
```

## Must Not

- Credit a call whose projected entries an earlier tuple arm takes first.
- Use mutation-runtime outcome vocabulary.

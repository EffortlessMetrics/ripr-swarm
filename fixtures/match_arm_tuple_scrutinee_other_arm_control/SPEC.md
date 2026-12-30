# Fixture: match_arm_tuple_scrutinee_other_arm_control

Spec: RIPR-SPEC-0229

## Given

Issue #17419 (step 2), control for `match_arm_tuple_scrutinee_selected`. The
same arm value changes, but the related test calls the owner with
`(Some(2), Some(3))`, which the earlier `(Some(x), Some(y))` arm takes on
both versions:

```rust
assert_eq!(match_arm_tuple_scrutinee_other_arm_control::product_hint(Some(2), Some(3)), Some(6));
```

## When

The exact diff is analyzed.

## Then

The earlier arm matches every component of the input, so the call selects
another arm and the changed arm stays unconfirmed. Every finding stays
`weakly_exposed`, and the match-arm findings name the observed tuple input.

```expected-classes
probe:src_lib.rs:match_arm:e53b387b -> weakly_exposed
probe:src_lib.rs:match_arm:62281e17 -> weakly_exposed
probe:src_lib.rs:return_value:979473eb -> weakly_exposed
```

## Must Not

- Credit a call that an earlier tuple arm takes first.
- Use mutation-runtime outcome vocabulary.

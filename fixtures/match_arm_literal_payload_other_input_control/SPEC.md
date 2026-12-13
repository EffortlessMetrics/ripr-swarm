# Fixture: match_arm_literal_payload_other_input_control

Spec: RIPR-SPEC-0229

## Given

Issue #17419 (step 1), control for `match_arm_literal_payload_selected`. The
same `Some(0) =>` arm value changes, but the related test calls the owner
with `Some(1)`, which the `_` arm takes on both versions:

```rust
assert_eq!(match_arm_literal_payload_other_input_control::retry_delay(Some(1)), None);
```

## When

The exact diff is analyzed.

## Then

The literal payload `1` differs from the arm's `0`, so the call selects
another arm and the changed arm stays unconfirmed. Every finding stays
`weakly_exposed`.

```expected-classes
probe:src_lib.rs:match_arm:9bb7ce4e -> weakly_exposed
probe:src_lib.rs:match_arm:a1a2fadc -> weakly_exposed
probe:src_lib.rs:return_value:6922967d -> weakly_exposed
```

## Must Not

- Credit a call whose payload literal differs from the arm's pattern.
- Use mutation-runtime outcome vocabulary.

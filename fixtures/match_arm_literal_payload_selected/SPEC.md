# Fixture: match_arm_literal_payload_selected

Spec: RIPR-SPEC-0229

## Given

Issue #17419 (step 1). `retry_delay` matches `attempt` with a refutable
literal-payload arm `Some(0) =>`, and the diff changes that arm's value from
`Some(1)` to `Some(5)`. The related integration test calls the owner with
exactly the payload the arm matches and pins the result:

```rust
assert_eq!(match_arm_literal_payload_selected::retry_delay(Some(0)), Some(5));
```

## When

The exact diff is analyzed.

## Then

The input `Some(0)` is read entry by entry against the arm's literal payload,
so the call selects the changed arm and the exact pin observes its value. Both
match-arm findings read `exposed`.

```expected-classes
probe:src_lib.rs:match_arm:9bb7ce4e -> exposed
probe:src_lib.rs:match_arm:a1a2fadc -> exposed
probe:src_lib.rs:return_value:6922967d -> weakly_exposed
```

## Must Not

- Leave an arm unconfirmed because its pattern holds a literal payload the
  test's input matches exactly.
- Use mutation-runtime outcome vocabulary.

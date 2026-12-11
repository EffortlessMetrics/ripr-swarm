# Fixture: match_arm_tuple_field_scrutinee_selected

Spec: RIPR-SPEC-0229

## Given

Issue #17419 (step 4). `carry_hint` takes two tuple parameters and matches
`(a.1, b.1)`, their second entries. The diff changes the value of the arm
`(Some(0), None) | (None, Some(0)) =>` from `Some(0)` to `Some(1)`, after an
earlier `(Some(x), Some(y))` arm. The related integration test passes tuple
literals and pins the result:

```rust
assert_eq!(match_arm_tuple_field_scrutinee_selected::carry_hint((3, None), (0, Some(0))), Some(1));
```

## When

The exact diff is analyzed.

## Then

Each projected component takes the entry of its tuple-literal argument, so
the call's input reads `(None, Some(0))`. The earlier arm is ruled out and the
changed arm's second alternative matches, so the exact pin observes the arm.
Both match-arm findings read `exposed`.

```expected-classes
probe:src_lib.rs:match_arm:82cb66a0 -> exposed
probe:src_lib.rs:match_arm:382c08bc -> exposed
probe:src_lib.rs:return_value:9d8ff592 -> weakly_exposed
```

## Must Not

- Leave an arm unconfirmed because the match reads positional fields of
  tuple parameters.
- Use mutation-runtime outcome vocabulary.

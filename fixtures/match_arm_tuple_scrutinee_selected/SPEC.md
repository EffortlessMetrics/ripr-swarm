# Fixture: match_arm_tuple_scrutinee_selected

Spec: RIPR-SPEC-0229

## Given

Issue #17419 (step 2). `product_hint` matches the tuple `(a, b)` of its two
parameters, and the diff changes the value of the arm
`(Some(0), None) | (None, Some(0)) =>` from `Some(0)` to `Some(5)`. An
earlier arm `(Some(x), Some(y))` takes any pair of `Some` values. The related
integration test calls the owner with one argument per tuple component and
pins the result:

```rust
assert_eq!(match_arm_tuple_scrutinee_selected::product_hint(None, Some(0)), Some(5));
```

## When

The exact diff is analyzed.

## Then

The call's arguments are read as the tuple `(None, Some(0))`. The earlier
arm is ruled out by its first component, and the second alternative of the
changed arm matches every component, so the call selects the changed arm and
the exact pin observes its value. Both match-arm findings read `exposed`.

```expected-classes
probe:src_lib.rs:match_arm:e53b387b -> exposed
probe:src_lib.rs:match_arm:62281e17 -> exposed
probe:src_lib.rs:return_value:979473eb -> weakly_exposed
```

## Must Not

- Leave an arm unconfirmed because the match reads a tuple of parameters.
- Use mutation-runtime outcome vocabulary.

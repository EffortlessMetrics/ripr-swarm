# Fixture: match_arm_tuple_field_let_bound_args_selected

Spec: RIPR-SPEC-0229

## Given

Issue #17419 (step 4b). `carry_hint` matches `(a.1, b.1)` of its two tuple
parameters, and the diff changes the arm
`(Some(0), None) | (None, Some(0)) =>` from `Some(0)` to `Some(1)`. The
related test has the shape `ripr agent stub` prints: each tuple argument is
bound once with `let`, and the expected value too:

```rust
let a = (3, None);
let b = (0, Some(0));
let expected = Some(1);
assert_eq!(match_arm_tuple_field_let_bound_args_selected::carry_hint(a, b), expected);
```

## When

The exact diff is analyzed.

## Then

Each argument name resolves to its single immutable tuple-literal
initializer, so the projected input reads `(None, Some(0))` and selects the
changed arm. Both match-arm findings read `exposed`.

```expected-classes
probe:src_lib.rs:match_arm:82cb66a0 -> exposed
probe:src_lib.rs:match_arm:382c08bc -> exposed
probe:src_lib.rs:return_value:9d8ff592 -> weakly_exposed
```

## Must Not

- Leave the stub's own test shape unconfirmed.
- Use mutation-runtime outcome vocabulary.

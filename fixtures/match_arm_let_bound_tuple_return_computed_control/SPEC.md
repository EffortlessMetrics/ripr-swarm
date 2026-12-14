# Fixture: match_arm_let_bound_tuple_return_computed_control

Spec: RIPR-SPEC-0229

## Given

Issue #17419 (step 3), control for `match_arm_let_bound_tuple_return_selected`.
The same `None =>` arm changes from `Some(1)` to `Some(2)`, but the tail tuple
computes its components from the binding,
`(u32::from(hi.is_some()), hi.map(|v| v.min(1)))`, which yields
`(1, Some(1))` for both arm values. The related test pins that tuple:

```rust
assert_eq!(match_arm_let_bound_tuple_return_computed_control::split_hint(None), (1, Some(1)));
```

## When

The exact diff is analyzed.

## Then

The binding is consumed before it is returned, so the match value may be
remapped and the selected call confirms nothing about the arm. Every finding
stays `weakly_exposed`.

```expected-classes
probe:src_lib.rs:match_arm:b46b9b87 -> weakly_exposed
probe:src_lib.rs:match_arm:c024d4f5 -> weakly_exposed
probe:src_lib.rs:return_value:cf66daaf -> weakly_exposed
```

## Must Not

- Credit an arm whose value reaches the return only through a computation.
- Use mutation-runtime outcome vocabulary.

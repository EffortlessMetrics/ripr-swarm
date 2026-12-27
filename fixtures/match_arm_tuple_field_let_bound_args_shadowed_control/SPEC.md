# Fixture: match_arm_tuple_field_let_bound_args_shadowed_control

Spec: RIPR-SPEC-0229

## Given

Issue #17419 (step 4b), control for
`match_arm_tuple_field_let_bound_args_selected`. The test first binds the
selecting tuples, then shadows both names with tuples whose second entries
are `Some`, which the earlier `(Some(x), Some(y))` arm takes:

```rust
let a: (usize, Option<usize>) = (3, None);
let b = (0, Some(0));
let a = (3, Some(2));
let b = (0, Some(4));
assert_eq!(match_arm_tuple_field_let_bound_args_shadowed_control::carry_hint(a, b), Some(8));
```

## When

The exact diff is analyzed.

## Then

A name bound more than once does not resolve, so the call's input stays
unreadable and nothing credits the changed arm. Every finding stays
`weakly_exposed`.

```expected-classes
probe:src_lib.rs:match_arm:82cb66a0 -> weakly_exposed
probe:src_lib.rs:match_arm:382c08bc -> weakly_exposed
probe:src_lib.rs:return_value:9d8ff592 -> weakly_exposed
```

## Must Not

- Resolve a shadowed name to an earlier binding.
- Use mutation-runtime outcome vocabulary.

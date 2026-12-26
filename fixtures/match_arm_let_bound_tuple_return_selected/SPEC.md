# Fixture: match_arm_let_bound_tuple_return_selected

Spec: RIPR-SPEC-0229

## Given

Issue #17419 (step 3). `split_hint` binds its match value with
`let hi = match carry { .. };` and returns it as one component of its tail
tuple, `(0, hi)`. The diff changes the `None =>` arm from `Some(1)` to
`Some(2)`. The related integration test selects that arm and pins the whole
returned tuple:

```rust
assert_eq!(match_arm_let_bound_tuple_return_selected::split_hint(None), (0, Some(2)));
```

## When

The exact diff is analyzed.

## Then

The binding is returned unchanged in one tuple position beside a literal, so
the match value is not remapped and the exact pin on the tuple observes the
selected arm's value. Both match-arm findings read `exposed`.

```expected-classes
probe:src_lib.rs:match_arm:b46b9b87 -> exposed
probe:src_lib.rs:match_arm:c024d4f5 -> exposed
probe:src_lib.rs:return_value:cf66daaf -> weakly_exposed
```

## Must Not

- Treat a binding returned as it stands inside a tuple as a remapped value.
- Use mutation-runtime outcome vocabulary.

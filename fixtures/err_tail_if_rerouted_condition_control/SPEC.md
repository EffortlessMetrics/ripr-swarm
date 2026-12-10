# Fixture: err_tail_if_rerouted_condition_control

Spec: RIPR-SPEC-0197

## Given

Issue #15274, PR #17301 review 7491260436. `check` ended in `if count > 70 { Err(OrderError::TooMany(1)) } else { Err(OrderError::TooMany(count - 58)) }`.
The diff lowers the condition to `count > 50`, changes the first arm to
`Err(OrderError::TooMany(2))` and turns the `else` arm into `Ok(count)`.

The related test pins the whole owner result:

```rust
assert_eq!(check(60), Err(OrderError::TooMany(2)));
```

The test passes on both versions: the old owner already returned
`Err(OrderError::TooMany(2))` for `60` from an arm the diff removed.

## When

```bash
cargo xtask fixtures err_tail_if_rerouted_condition_control
```

## Then

The new owner's only source of `OrderError::TooMany` is the changed first arm, but the
diff also removes other lines of the owner, so the old owner is not the new
one with the changed line swapped back. The error-variant pin is refused and
the exact pin is not credited: the changed `error_path` and `return_value`
findings stay `weakly_exposed`, as do the other findings the diff produces.

```expected-classes
probe:src_lib.rs:call_deletion:333a2d19 -> weakly_exposed
probe:src_lib.rs:error_path:693e9f66 -> weakly_exposed
probe:src_lib.rs:error_path:89b55c00 -> weakly_exposed
probe:src_lib.rs:predicate:d5fbf0ce -> weakly_exposed
probe:src_lib.rs:return_value:af21f80f -> weakly_exposed
probe:src_lib.rs:return_value:f9932b3f -> weakly_exposed
```

## Must Not

- Read the changed error arm `exposed` from the new owner alone when the
  diff removed an arm or return that may have built the pinned error.
- Use mutation-runtime outcome vocabulary.

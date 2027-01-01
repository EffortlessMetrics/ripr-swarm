# Fixture: err_one_line_tail_if_reroute_control

Spec: RIPR-SPEC-0197

## Given

Issue #17305. `check` ends in a tail `if` written on one source line:
`if count > 70 { Err(OrderError::TooMany(1)) } else { Err(OrderError::TooMany(count - 58)) }`.
The diff rewrites that one line to
`if count > 50 { Err(OrderError::TooMany(2)) } else { Ok(count) }`, so the
line is the owner's only change, but the edit also lowers the condition and
removes the `else` arm that built the error.

The related test pins the whole owner result:

```rust
assert_eq!(check(60), Err(OrderError::TooMany(2)));
```

The test passes on both versions: the old owner already returned
`Err(OrderError::TooMany(2))` for `60` from the removed `else` arm.

## When

```bash
cargo xtask fixtures err_one_line_tail_if_reroute_control
```

## Then

The edit does not stay inside one `Err(..)` payload of the changed line, so
the old owner is not the new one with that payload swapped back. The
error-variant pin is refused and every finding stays `weakly_exposed`.

```expected-classes
probe:src_lib.rs:error_path:693e9f66 -> weakly_exposed
probe:src_lib.rs:predicate:d5fbf0ce -> weakly_exposed
probe:src_lib.rs:return_value:f9932b3f -> weakly_exposed
```

## Must Not

- Read the changed error arm `exposed` when the same line's edit also
  changed its condition or another arm.
- Use mutation-runtime outcome vocabulary.

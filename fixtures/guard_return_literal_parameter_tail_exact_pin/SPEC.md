# Fixture: guard_return_literal_parameter_tail_exact_pin

Spec: RIPR-SPEC-0197

## Given

Issue #15274, guard-return closed pins (#14387). `capped` changes its guard
`return 10;` to `return 11;`. The tail returns the parameter `n`, so the
literal is not the owner's only source of its value, and the scalar
early-return gate refuses it. The closed subset still reads the owner, before
and after, as one `if n > 3 { return RET; }` guard and the tail `n`.

The related test pins an input that takes the guard:

```rust
assert_eq!(capped(4), 11);
```

## When

```bash
cargo xtask fixtures guard_return_literal_parameter_tail_exact_pin
```

## Then

The changed `return 11;` leaves the owner directly, so the propagation
witness completes (`closed_guard_return_owner_exit`). The closed pin runs both
versions on `4`: the old owner returns `10`, the new one `11`, so the pin
tells them apart and the finding is `exposed`.

```expected-classes
probe:src_lib.rs:return_value:cdc1d08d -> exposed
```

## Must Not

- Refuse the propagation witness because the tail is a parameter (the
  pre-#15274 reading, which left this exact pin `weakly_exposed` with
  `propagate: weak`).
- Use mutation-runtime outcome vocabulary.

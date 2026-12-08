# Fixture: guard_return_literal_parameter_tail_input_control

Spec: RIPR-SPEC-0197

## Given

Issue #15274, the control for
`guard_return_literal_parameter_tail_exact_pin`. The same `capped` change
(`return 10;` to `return 11;` beside the tail `n`), but the related test pins
an input that takes the tail:

```rust
assert_eq!(capped(2), 2);
```

## When

```bash
cargo xtask fixtures guard_return_literal_parameter_tail_input_control
```

## Then

The witness completes as in the positive fixture, but the closed pin runs
both versions on `2` and both return `2`, so the pin cannot tell them apart
and the finding stays `weakly_exposed`.

```expected-classes
probe:src_lib.rs:return_value:cdc1d08d -> weakly_exposed
```

## Must Not

- Credit a pin whose input never reaches the changed guard.
- Use mutation-runtime outcome vocabulary.

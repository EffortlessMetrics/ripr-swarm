# Fixture: binding_return_uncalled_closure_pin_control

Spec: RIPR-SPEC-0357

## Given

Issue #18859. `split` returns `(high, low)`, and the diff changes the
`low` initializer from `byte & 0x0f` to `byte & 0x07`. The only related
assertion pins the tuple exactly, but it sits in a closure the test never
calls:

```rust
let _check = || assert_eq!(split(0x6b), (6, 11));
```

## When

```bash
cargo xtask fixtures binding_return_uncalled_closure_pin_control
```

## Then

The pin never runs, so `cargo test` passes on both versions. The tuple
element reading does not evaluate it, and the finding keeps
`static_unknown` instead of reading `exposed`.

```expected-classes
probe:src_lib.rs:static_unknown:e9bad0c1 -> static_unknown
```

## Must Not

- Evaluate an assertion the execution admission refuses as a binding-return
  pin.
- Use mutation-runtime outcome vocabulary.

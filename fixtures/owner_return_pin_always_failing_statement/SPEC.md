# Fixture: owner_return_pin_always_failing_statement

Spec: RIPR-SPEC-0197

## Given

The return of `weight(input)` changes from `input * 2` to `input * 3`. Every
related test pins the new value with `assert_eq!(weight(4), 12)` and also
holds a top-level statement that fails whatever the owner returns:

```rust
assert_eq!(weight(4), 12);
assert_eq!(1, 2);         // also assert!(false); and panic!(..)
```

and the same pin after a leading `assert_eq!(1, 2);`.

## When

`cargo xtask fixtures owner_return_pin_always_failing_statement` runs the
public analyzer.

## Then

The return-value finding stays below `exposed`. Each test fails on the old
source and on the changed one, so its pin cannot be the reason it fails or
passes: the pin is not credited as a discriminator (#19186).

**This fixture must NEVER read `exposed`.** It is the RIPR-SPEC-0108
false-credit control for the owner-return pin's execution admission.

## Must Not

- Credit an owner pin in a test whose top-level body holds an always-failing
  literal statement.
- Use mutation-runtime outcome vocabulary.

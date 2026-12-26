# Fixture: rust_reversed_operand_contradicted_pin

Spec: RIPR-SPEC-0233

## Given

`f` returns `1` and the edit changes it to `2`. The only test asserts
`assert_eq!(7, f())`, writing the expected literal first (#18248).

## When

Run `cargo xtask fixtures rust_reversed_operand_contradicted_pin`.

## Then

The assertion fails on both the old and the new `f`, so it cannot notice the
change. The contradiction fold reads either operand order, so the test's
activation credit is withheld and the single return-value finding reads
`infection_unknown`, the same as for `assert_eq!(f(), 7)`.

```expected-classes
probe:src_lib.rs:return_value:491b6888 -> infection_unknown
```

## Must Not

- Report `exposed` because the owner call is the second operand.

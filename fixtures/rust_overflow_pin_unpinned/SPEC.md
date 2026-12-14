# Fixture: rust_overflow_pin_unpinned

Spec: RIPR-SPEC-0197

## Given

`sum(a: u8, b: u8)` changes from `a * b` to `a + b`. The only test pins
`sum(250, 10) == 77`. Both versions overflow `u8` for those operands: they
panic under the default test profile and wrap to 196 (old) and 4 (new) in a
release build.

## When

`ripr check` analyzes the changed tail.

## Then

77 is neither version's in-range nor wrapped result, so the test fails on both
versions and cannot notice the change: the finding is not `exposed` (#19611).

```expected-classes
probe:src_lib.rs:return_value:96589bb2 -> weakly_exposed
```

## Must Not

Credit a pinned value neither version returns because the reader gave an
overflowing version no value.

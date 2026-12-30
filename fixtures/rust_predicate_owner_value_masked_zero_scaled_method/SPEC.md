# Fixture: rust_predicate_owner_value_masked_zero_scaled_method

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #17872

## Given

A method owner's predicate changes from `price > 100` to `price >= 100`, so
`Meta::discount(100)` returns `100` before and `91` after. The one test
asserts on `m.discount(100) * 0`, which is `0` for either version.

## When

`cargo xtask fixtures rust_predicate_owner_value_masked_zero_scaled_method` runs the public diff analyzer.

## Then

The predicate finding reads `weakly_exposed`: the zero-scaled compared operand
does not carry the owner call's result (#14206, #17872), so the related test
is credited no stronger than weak, with miss `observation_unconfirmed`.

```expected-classes
probe:src_lib.rs:predicate:41124a22 -> weakly_exposed
```

## Must Not

- Read `exposed` or a strong oracle from an exact assertion whose compared
  operand is the owner's method call multiplied by a zero literal.
- Claim a runtime mutation outcome; this is static evidence only.

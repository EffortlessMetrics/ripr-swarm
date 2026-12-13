# Fixture: python_none_identity_validator_raises

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

A validator accepts a blank string and the country codes US and DE. The
test asserts `validate_country_code("") is None`.

## When

The changed predicate accepts `"x"` in place of the empty string.

## Then

The empty string returned None before the edit and now raises. Its assertion detects the change. The row records a strong `exact_value` assertion. The predicate
finding reads `exposed` (#18100 J2).

```expected-classes
probe:src_validation.py:python_preview:4c88d48a -> exposed
```

## Must Not

Grade the successful empty-input pin as a weak comparison.

# Fixture: python_none_identity_validator_returns

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

A validator accepts a blank string and the country codes US and DE. The
test asserts `validate_country_code("US") is None`.

## When

The changed predicate accepts `"x"` in place of the empty string.

## Then

The accepted country code reaches the implicit return on both versions. The row
records a strong `exact_value` assertion and an observed return. The predicate
finding reads `weakly_exposed`. Its suggested test calls the validator with the
empty string, which returns None before the edit and raises after it (#18100 J2).

```expected-classes
probe:src_validation.py:python_preview:4c88d48a -> weakly_exposed
```

## Must Not

Credit a call whose outcome is None on both sides of the change.

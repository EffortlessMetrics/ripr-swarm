# Fixture: python_isinstance_guard_str_input_entered_control

Spec: RIPR-SPEC-0260

## Given

The same `to_bool` and the same `val.lower()` to `val.casefold()` diff as
`python_isinstance_guard_container_input_no_exposed_credit`, but the strong
related test calls `to_bool("maybe")` under
`pytest.raises(ValueError, match=...)`. A `str` input satisfies
`isinstance(val, str)`, so the changed line runs under that input.

## When

`cargo xtask fixtures python_isinstance_guard_str_input_entered_control`

## Then

The finding keeps the existing `exposed` reading: the guarded-arm gate
excludes a row only when the guard is provably false for it.

```expected-classes
probe:src_convert.py:python_preview:2243d62b -> exposed
```

## Must Not

Demote the finding because the sibling container-input fixture is demoted.

# Fixture: python_expected_matcher_value_control

Spec: RIPR-SPEC-0238

## Given

`price` changes `n * 3` to `n * 4`. The only test asserts `price(2) == Six()`, where `Six` is a class defined in the test file whose `__eq__` returns `other == 6`. The test passes on the old code and fails on the new code.

## When

`cargo xtask fixtures python_expected_matcher_value_control`

## Then

The finding stays `exposed`: a value-comparing `__eq__` pins the changed value, so the equality keeps the exact reading (rule 1, #17967).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> exposed
```

## Must Not

Withhold the credit of a value-comparing matcher because another matcher shape is permissive.

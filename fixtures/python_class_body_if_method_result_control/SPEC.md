# Fixture: python_class_body_if_method_result_control

Spec: RIPR-SPEC-0028

## Given

The same class. The edit changes what the `if` version returns, and the test
compares that result. It passes before the edit and fails after it.

## When

`cargo xtask fixtures python_class_body_if_method_result_control`

## Then

The finding reads `exposed`. The other version only raises, so a test that gets a
result ran the edited one (#21803).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:5c96e19f -> exposed
```

## Must Not

The rule for two versions must not withhold this credit.

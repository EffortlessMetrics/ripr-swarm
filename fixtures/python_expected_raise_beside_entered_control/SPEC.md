# Fixture: python_expected_raise_beside_entered_control

Spec: RIPR-SPEC-0260

## Given

The same edit and the same first test as `python_expected_raise_beside_value_weakly_exposed`, with a second test that asserts `clamp(9, 5) == 5`. That test fails on the old code.

## When

`cargo xtask fixtures python_expected_raise_beside_entered_control`

## Then

The finding reads `exposed`: one call enters the guard and its assertion sees the changed value (#21846).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:daad7143 -> exposed
```

## Must Not

Withhold credit from a test that runs the changed line because another test checks for an exception.

# Fixture: python_saved_expected_same_method_control

Spec: RIPR-SPEC-0238

## Given

`K.size` changes one line. The control of `python_saved_expected_same_method`: the same change, with the expected value a literal the test states itself (#21738).

## When

`cargo xtask fixtures python_saved_expected_same_method_control`

## Then

The finding is `exposed`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_ver.py:python_preview:62b08ab3 -> exposed
```

## Must Not

Withhold credit from an exact literal expectation.

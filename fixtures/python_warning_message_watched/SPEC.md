# Fixture: python_warning_message_watched

Spec: RIPR-SPEC-0224

## Given

The text of a `warnings.warn` call written over several lines changes. The test
expects the new text with `pytest.warns(..., match=...)`.

## When

`cargo xtask fixtures python_warning_message_watched`

## Then

The finding is `exposed`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:v1-81bf94c5 -> exposed
```

## Must Not

Do not lower a finding whose test looks at the warning.

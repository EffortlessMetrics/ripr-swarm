# Fixture: python_text_that_fills_its_column_control

Spec: RIPR-SPEC-0238

## Given

`column` aligns a label in eight columns. The test passes `"total"`, three letters short of the column.

## When

`f"{label:>8}"` becomes `f"{label:<8}"`.

## Then

One `exposed` finding: the spaces move to the other side, and the test fails.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:3753c8ed -> exposed
```

## Must Not

Lower a change that the test notices.

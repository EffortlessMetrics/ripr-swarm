# Fixture: python_text_that_fills_its_column

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`column` aligns a label in eight columns. The test passes `"subtotal"`, eight letters long.

## When

`f"{label:>8}"` becomes `f"{label:<8}"`.

## Then

One `weakly_exposed` finding: a text as wide as its column reads the same on either side (#23379).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:3753c8ed -> weakly_exposed
```

## Must Not

Credit a test whose text leaves no room to align.

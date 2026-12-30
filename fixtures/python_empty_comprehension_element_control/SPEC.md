# Fixture: python_empty_comprehension_element_control

Spec: RIPR-SPEC-0028

## Given

The same owner and edit as `python_empty_comprehension_not_credited`. The only test asserts `triple([1]) == [3]`, which fails on the old code and passes on the new code.

## When

`cargo xtask fixtures python_empty_comprehension_element_control`

## Then

The finding stays `exposed`: an observed call evaluates the element (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:4858c976 -> exposed
```

## Must Not

Withhold credit for an element edit when an observed call evaluates the element.

# Fixture: python_reordered_list_on_the_if_line_control

Spec: RIPR-SPEC-0238

## Given

`pick` returns a list on the line of its `if`. The test compares the list itself.

## When

`if n: return [n, 1]` becomes `if n: return [1, n]`.

## Then

One `exposed` finding: the order changes and the test fails.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:135ba39e -> exposed
```

## Must Not

Lower a change that the test notices.

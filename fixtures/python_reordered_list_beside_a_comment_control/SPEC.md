# Fixture: python_reordered_list_beside_a_comment_control

Spec: RIPR-SPEC-0238

## Given

`pick` returns a list beside a comment. The test compares the list itself.

## When

`return [n, 1]  # smallest first` becomes `return [1, n]  # smallest first`.

## Then

One `exposed` finding: the order changes and the test fails.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:388cdbd8 -> exposed
```

## Must Not

Lower a change that the test notices.

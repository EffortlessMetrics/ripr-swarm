# Fixture: python_reordered_list_beside_a_comment

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`pick` returns a list beside a comment. The test sorts the list.

## When

`return [n, 1]  # smallest first` becomes `return [1, n]  # smallest first`.

## Then

One `weakly_exposed` finding: `sorted` hides the order, as it does without the comment (#23555).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:388cdbd8 -> weakly_exposed
```

## Must Not

Credit a check that cannot see the order.

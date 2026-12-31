# Fixture: python_reordered_list_on_the_if_line

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`pick` returns a list on the line of its `if`. The test sorts the list.

## When

`if n: return [n, 1]` becomes `if n: return [1, n]`.

## Then

One `weakly_exposed` finding: `sorted` hides the order, as it does when the `return` has a line of its own (#23490).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:135ba39e -> weakly_exposed
```

## Must Not

Credit a check that cannot see the order.

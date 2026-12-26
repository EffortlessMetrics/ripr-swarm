# Fixture: python_empty_comprehension_not_credited

Spec: RIPR-SPEC-0028

## Given

`triple` returns `[value * 2 for value in values]`, and the edit changes the element to `value * 3`. The only test asserts `triple([]) == []`. The list is empty, so Python never evaluates the element and the test passes on the old and the new code.

## When

`cargo xtask fixtures python_empty_comprehension_not_credited`

## Then

The finding reads `weakly_exposed` and asks for `values` holding at least one element (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:4858c976 -> weakly_exposed
```

## Must Not

Credit an edit to a comprehension element as `exposed` when every observed iterable is empty.

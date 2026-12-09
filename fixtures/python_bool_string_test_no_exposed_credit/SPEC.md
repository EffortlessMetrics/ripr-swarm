# Fixture: python_bool_string_test_no_exposed_credit

Spec: RIPR-SPEC-0238

## Given

`pair` changes the returned text from `"v%d-final" % n` to `"v%d-rc" % n`. The only test asserts `pair(2).startswith("v2") == True`. The real test passes on the old and the new code.

## When

`cargo xtask fixtures python_bool_string_test_no_exposed_credit`

## Then

The finding is `weakly_exposed`: a bool-returning string test reads one bit of the result, so the `== True` comparison is not an exact pin of it (rule 30, #17968).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:c3df8700 -> weakly_exposed
```

## Must Not

Credit the change as `exposed` because the one-bit check is spelled as an `==` comparison.

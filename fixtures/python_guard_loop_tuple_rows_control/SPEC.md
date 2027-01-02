# Fixture: python_guard_loop_tuple_rows_control

Spec: RIPR-SPEC-0260

## Given

The same `singular`, edit and loop as `python_guard_loop_tuple_rows`, but the rows are `(("cats", "cat"), ("", ""))`. The second row passes the empty word and its assertion fails on the new version (#23254).

## When

`cargo xtask fixtures python_guard_loop_tuple_rows_control`

## Then

The finding is `exposed`: one row of the first column enters `word == ""` and the exact assertion reads the changed return.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_words.py:python_preview:cebf9ff9 -> exposed
```

## Must Not

Withhold the credit when a row does enter the guard.

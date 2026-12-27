# Fixture: python_changed_text_repeated_by_test

Spec: RIPR-SPEC-0238

## Given

Issue #21274. `add` stores a label. The change rewords its text from `size of the data` to
`name of the data`. The test compares the label with the whole new text and fails on
the old version.

## When

`cargo xtask fixtures python_changed_text_repeated_by_test`

## Then

The finding is `exposed`: the test repeats the changed text.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_table.py:python_preview:v1-5b5add1a -> exposed
```

## Must Not

- Read `weakly_exposed` because the changed word stands inside a string.

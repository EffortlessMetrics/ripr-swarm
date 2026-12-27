# Fixture: python_changed_text_word_in_other_key

Spec: RIPR-SPEC-0238

## Given

Issue #21274. `add` stores a label. The change rewords its text from `size of the data` to
`name of the data`. The only test reads `rows["total-name"]`, whose key happens to
hold the word `name`, and passes on both versions.

## When

`cargo xtask fixtures python_changed_text_word_in_other_key`

## Then

The finding is `weakly_exposed`: the word stands inside a text on the changed
line and inside another key in the test, so the test does not read the text.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_table.py:python_preview:v1-5b5add1a -> weakly_exposed
```

## Must Not

- Read `exposed` because a word of the new text also occurs in another key.

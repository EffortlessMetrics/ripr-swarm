# Fixture: python_guard_loop_tuple_rows

Spec: RIPR-SPEC-0260

## Given

`singular` returns early for the empty word. The diff changes that early `return word` to `return None`. The only test loops over rows written in the loop header, `for word, expected in (("cats", "cat"), ("dogs", "dog"))`, and asserts `singular(word) == expected`. No row passes the empty word, so the test holds on both versions (#23254).

## When

`cargo xtask fixtures python_guard_loop_tuple_rows`

## Then

The finding is `weakly_exposed`: the tuple target gives `word` the first column of the rows, `"cats"` and `"dogs"`, and neither enters `word == ""`.

Why the cards: the one assertion names the owner directly and cannot tell the versions apart, so the finding carries one `Direct` repair card.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_words.py:python_preview:cebf9ff9 -> weakly_exposed
```

## Must Not

Leave the loop unread and report `exposed` for a line no row reaches.

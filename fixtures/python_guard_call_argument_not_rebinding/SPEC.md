# Fixture: python_guard_call_argument_not_rebinding

Spec: RIPR-SPEC-0260

## Given

`singular` returns early for the empty word. The diff changes that early `return word` to `return None`. Above the guard the function assigns a call that takes the parameter and another argument, `rank = rank_of(word, {})`. The only test asserts `singular("cats") == "cat"`, which holds on both versions (#23254).

## When

`cargo xtask fixtures python_guard_call_argument_not_rebinding`

## Then

The finding is `weakly_exposed`: `rank = rank_of(word, {})` binds only `rank`, so the guard still reads the test's argument, and `"cats"` does not enter `word == ""`.

Why the cards: the one assertion names the owner directly and cannot tell the versions apart, so the finding carries one `Direct` repair card.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_words.py:python_preview:cebf9ff9 -> weakly_exposed
```

## Must Not

Read `word,` in the call's argument list as a destructuring target, treat `word` as rebound, and report `exposed` for a line no tested input reaches.

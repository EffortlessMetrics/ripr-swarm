# Fixture: python_unread_result_part

Spec: RIPR-SPEC-0238

## Given

The function builds a list, and the edit changes its second item. A later
`append` adds the first value again, so `[-1]` is no longer the item the edit
changes. The only test reads `[-1]`.

## When

`cargo xtask fixtures python_unread_result_part`

## Then

The finding is `weakly_exposed`. It shows the whole result of the tested call
with the old and the new line and asks for an assertion on it.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:09f36077 -> weakly_exposed
```

## Must Not

Do not match the subscript with a position of the list literal: the list has
changed since.

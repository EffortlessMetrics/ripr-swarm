# Fixture: python_seen_items_equal_answers

Spec: RIPR-SPEC-0238

## Given

`break` becomes `continue` in a loop that drops names it has seen. The function
keeps them in a set. The only test passes a list whose repeated name comes
last, so both versions return the same list.

## When

`cargo xtask fixtures python_seen_items_equal_answers`

## Then

The finding is `weakly_exposed`. It names a list both versions answer differently.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:806bbd80 -> weakly_exposed
```

## Must Not

Do not read `exposed` from an exact assertion on a value the edit leaves as it
was.

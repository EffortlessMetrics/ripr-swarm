# Fixture: python_unread_result_part_told_apart

Spec: RIPR-SPEC-0238

## Given

The edit of `python_unread_result_part`, with a second test that reads `[1]`,
the item the edit changes.

## When

`cargo xtask fixtures python_unread_result_part_told_apart`

## Then

The finding is `exposed`: the second test passes on one version only.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:09f36077 -> exposed
```

## Must Not

Do not withhold credit because another assertion reads a part that stays the
same.

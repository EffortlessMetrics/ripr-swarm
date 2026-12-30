# Fixture: python_seen_items_one_call_apart

Spec: RIPR-SPEC-0238

## Given

`break` becomes `continue` in a loop that drops names it has seen. The function
keeps them in a set. The only test passes a list with a name after the
repeated one, which only the new version returns.

## When

`cargo xtask fixtures python_seen_items_one_call_apart`

## Then

The finding is `exposed`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:806bbd80 -> exposed
```

## Must Not

Do not lower a finding whose test gets two answers.

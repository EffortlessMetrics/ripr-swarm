# Fixture: python_inserted_guard_entered_control

Spec: RIPR-SPEC-0260

## Given

The same edit as `python_inserted_guard_unentered_weakly_exposed`. The only test asserts `expand(["a", ""]) == ["A"]`. The second word is empty, so the new arm runs: the test fails without the two lines and passes with them.

## When

`cargo xtask fixtures python_inserted_guard_entered_control`

## Then

Both inserted lines stay `exposed`: an observed input enters the arm (#11739).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:2996628a -> exposed
probe:src_lib.py:python_preview:43fc959d -> exposed
```

## Must Not

Withhold credit for an inserted arm an observed input enters.

# Fixture: python_membership_constant_member_control

Spec: RIPR-SPEC-0260

## Given

The same owner as `python_membership_constant_absent_weakly_exposed`: `code` returns under `if name in COLORS:` with `COLORS = ("red", "green")`, and the edit changes that return from `1` to `2`. The test asserts `code("red") == 2`. `"red"` is a member, so the test enters the arm and tells the old code from the new.

## When

`cargo xtask fixtures python_membership_constant_member_control`

## Then

The finding keeps `exposed`: a strong related call passes a member of the tuple (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:daed3389 -> exposed
```

## Must Not

Withhold credit from an edit under `if name in COLORS:` when an observed input is a member of the tuple constant.

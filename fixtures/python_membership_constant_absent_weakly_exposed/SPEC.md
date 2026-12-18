# Fixture: python_membership_constant_absent_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

`code` returns under `if name in COLORS:`, where `COLORS = ("red", "green")` is a module-level tuple bound once. The edit changes that return from `1` to `2`. The only test asserts `code("pink") == 0`. `"pink"` is not a member, so the test passes on the old and the new code.

## When

`cargo xtask fixtures python_membership_constant_absent_weakly_exposed`

## Then

The finding reads `weakly_exposed` with missing input `name in COLORS`: no strong related call passes a member of the tuple the constant names (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:daed3389 -> weakly_exposed
```

## Must Not

Credit an edit under `if name in COLORS:` as `exposed` when `COLORS` is a module tuple constant nothing rebinds and every observed input is absent from it.

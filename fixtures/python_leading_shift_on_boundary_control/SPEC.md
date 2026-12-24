# Fixture: python_leading_shift_on_boundary_control

Spec: RIPR-SPEC-0028

## Given

`pages(count)` opens with `count -= 1` and then tests `if count > 5:`. The edit changes the comparison to `count >= 5`. The test asserts `pages(6) == "few"`.

## When

`cargo xtask fixtures python_leading_shift_on_boundary_control`

## Then

The finding reads `exposed`: the compared value is `6 - 1 = 5`, where the old comparison is false and the new one true, so the test fails on the new code (#20310).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:40401d7b -> exposed
```

## Must Not

Withhold credit from a call whose shifted value splits the old and the new comparison.

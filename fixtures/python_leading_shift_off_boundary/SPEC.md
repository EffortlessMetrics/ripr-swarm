# Fixture: python_leading_shift_off_boundary

Spec: RIPR-SPEC-0028

## Given

`pages(count)` opens with `count -= 1` and then tests `if count > 5:`. The edit changes the comparison to `count >= 5`. The test asserts `pages(5) == "few"`.

## When

`cargo xtask fixtures python_leading_shift_off_boundary`

## Then

The finding reads `weakly_exposed`: the compared value is `5 - 1 = 4`, the old and the new comparison are both false for it, and the test passes on both versions (#20310).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:40401d7b -> weakly_exposed
```

## Must Not

Credit a changed comparison as `exposed` when the function shifts the compared parameter by a leading integer constant and every call's shifted value gives the old and the new comparison the same result.

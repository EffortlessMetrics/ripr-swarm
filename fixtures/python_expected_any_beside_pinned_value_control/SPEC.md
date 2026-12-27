# Fixture: python_expected_any_beside_pinned_value_control

Spec: RIPR-SPEC-0238

## Given

`cfg` changes `"size": n * 3` to `"size": n * 4` in its returned dict. The test asserts `cfg(2) == {"size": 6, "unit": ANY}`: the changed value is pinned and only the unchanged one is `ANY`. The test passes on the old code and fails on the new code.

## When

`cargo xtask fixtures python_expected_any_beside_pinned_value_control`

## Then

The finding stays `exposed`: a display that mixes `ANY` with a pinned value keeps the exact reading (rule 1, #17967).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:211c0d51 -> exposed
```

## Must Not

Withhold the credit of an exact expected value because another value of the same display is `ANY`.

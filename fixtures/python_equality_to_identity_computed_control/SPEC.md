# Fixture: python_equality_to_identity_computed_control

Spec: RIPR-SPEC-0028

## Given

`truncate(level)` returns 1 when `level == "build"` and 2 otherwise. The edit changes `==` to `is`. The test asserts `truncate("".join(["bu", "ild"])) == 1`.

## When

`cargo xtask fixtures python_equality_to_identity_computed_control`

## Then

The finding reads `exposed`: the joined text equals `"build"` and is another object, so the test fails on the new code (#20843).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:16653d45 -> exposed
```

## Must Not

Withhold credit when a test passes a computed value.

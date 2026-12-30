# Fixture: python_equality_changed_field_read_control

Spec: RIPR-SPEC-0238

## Given

`Version` declares `pre` with `field(default="", compare=False)`. `bump_pre` returns `Version(self.patch, token + ".1")`, and the edit makes it `".2"`. The test asserts `Version(5).bump_pre("rc").pre == "rc.1"`.

## When

`cargo xtask fixtures python_equality_changed_field_read_control`

## Then

The finding reads `exposed`: the assertion reads the changed field itself, and the test fails on the new code (#20314).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:61f99e35 -> exposed
```

## Must Not

Withhold credit from a read of the field because the class leaves it out of `==`.

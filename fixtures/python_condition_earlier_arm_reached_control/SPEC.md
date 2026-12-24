# Fixture: python_condition_earlier_arm_reached_control

Spec: RIPR-SPEC-0028

## Given

`size` widens `elif n > 5:` to `elif n >= 5:` under `if n > 9:`. The call with 5 skips the first arm and reaches the changed condition; the versions give different results.

## When

`cargo xtask fixtures python_condition_earlier_arm_reached_control`

## Then

The finding stays `exposed`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_shop.py:python_preview:4e93c0b2 -> exposed
```

## Must Not

Withhold credit because an earlier arm exists that the call does not take.

# Fixture: python_condition_raise_from_changed_arm_control

Spec: RIPR-SPEC-0028

## Given

`label` widens `n > 5` to `n >= 5`, and the arm raises `ValueError`. The test expects that exception for `n == 5`, which the old code does not raise.

## When

`cargo xtask fixtures python_condition_raise_from_changed_arm_control`

## Then

The finding stays `exposed`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_shop.py:python_preview:941e32dd -> exposed
```

## Must Not

Withhold credit because the call is asserted to raise when the raise is the changed arm's own.

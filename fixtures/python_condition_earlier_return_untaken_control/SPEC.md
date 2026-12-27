# Fixture: python_condition_earlier_return_untaken_control

Spec: RIPR-SPEC-0028

## Given

`price` widens `value < floor` to `value <= floor`. The call passes `flag=False`, so it reaches the condition with `value == floor`.

## When

`cargo xtask fixtures python_condition_earlier_return_untaken_control`

## Then

The finding stays `exposed`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_shop.py:python_preview:cf53f73d -> exposed
```

## Must Not

Withhold credit because an earlier return exists that the call does not take.

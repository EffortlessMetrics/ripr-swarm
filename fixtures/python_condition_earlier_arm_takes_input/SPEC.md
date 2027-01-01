# Fixture: python_condition_earlier_arm_takes_input

Spec: RIPR-SPEC-0028

## Given

`size` adds `elif n > 5:` under `if n > 3:`. Every input above 5 takes the first arm, so the added arm never runs and both versions pass.

## When

`cargo xtask fixtures python_condition_earlier_arm_takes_input`

## Then

Both findings stay below `exposed`: a call an earlier arm takes is no boundary witness (#20271).

No number enters the added arm, so its body names no input for a test to add and carries no repair card.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_shop.py:python_preview:9534d701 -> weakly_exposed
probe:src_shop.py:python_preview:aed3df7b -> weakly_exposed
```

## Must Not

Credit the added condition or its arm from a call that never evaluates it.

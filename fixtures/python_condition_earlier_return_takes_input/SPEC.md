# Fixture: python_condition_earlier_return_takes_input

Spec: RIPR-SPEC-0028

## Given

`price` widens `value < floor` to `value <= floor`. The call with `value == floor` returns at `if flag` first; the other call is off the boundary.

## When

`cargo xtask fixtures python_condition_earlier_return_takes_input`

## Then

The finding is `weakly_exposed` and names the call and the earlier `if` (#20271).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_shop.py:python_preview:cf53f73d -> weakly_exposed
```

## Must Not

Credit a boundary input from a call that returns before the changed condition.

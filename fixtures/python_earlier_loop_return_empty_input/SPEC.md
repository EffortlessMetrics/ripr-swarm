# Fixture: python_earlier_loop_return_empty_input

Spec: RIPR-SPEC-0260

## Given

The same `pairs`, called with `[]`, which never enters the loop, so the test fails on the old code.

## When

`cargo xtask fixtures python_earlier_loop_return_empty_input`

## Then

The finding stays `exposed`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:fd282dc5 -> exposed
```

## Must Not

Withhold credit from an input that gets past the earlier exit.

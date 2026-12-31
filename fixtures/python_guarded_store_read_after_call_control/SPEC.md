# Fixture: python_guarded_store_read_after_call_control

Spec: RIPR-SPEC-0238

## Given

`put` stores into the dict its caller passes, under an `if`, and returns `count`. The test keeps the dict and compares it after the call.

## When

The stored value changes to `count + 1`, and the test fails on the old line.

## Then

The finding stays `exposed`: the test reads the stored value (#23208).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_svc.py:python_preview:4558ed88 -> exposed
```

## Must Not

Withhold credit because the result does not carry the store.

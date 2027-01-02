# Fixture: python_setup_helper_out_of_reach_control

Spec: RIPR-SPEC-0238

## Given

`setUp` calls `self._start_fakes()`, which patches `os.getcwd`. The changed
function does not use it, so the test passes before the edit and fails after.

## When

`cargo xtask fixtures python_setup_helper_out_of_reach_control`

## Then

The finding is `exposed`: the helper replaces nothing the changed function
uses (#22845).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:shipping.py:python_preview:32401d93 -> exposed
```

## Must Not

- Withhold credit for a patch the changed function cannot reach.

# Fixture: python_loop_element_guard_entered_control

Spec: RIPR-SPEC-0260

## Given

The same owner and edit as `python_loop_element_guard_unentered_weakly_exposed`. The only test asserts `expand(["a", ""]) == ["a", "*"]`. The second word is empty, so the changed line runs: the test fails on the old code and passes on the new code.

## When

`cargo xtask fixtures python_loop_element_guard_entered_control`

## Then

The finding stays `exposed`: one element enters the guard, so the row is not excluded (#11739).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:fae6eb9b -> exposed
```

## Must Not

Withhold credit when some element enters the guard, or when static evidence cannot decide the guard for every element.

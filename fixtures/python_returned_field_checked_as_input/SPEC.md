# Fixture: python_returned_field_checked_as_input

Spec: RIPR-SPEC-0238

## Given

Issue #22887. The change adds `label`, which returns `self.spec + "!"`. The only
test checks `box.spec == "a"` and calls `box.label()` without checking what it
returns, so it passes whatever `label` returns.

## When

`cargo xtask fixtures python_returned_field_checked_as_input`

## Then

The finding on the `return` is `weakly_exposed`: `spec` is an input of the
changed line, not its result.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_box.py:python_preview:5cc4df35 -> weakly_exposed
```

## Must Not

- Read `exposed` because the test checks a field that the changed line reads.

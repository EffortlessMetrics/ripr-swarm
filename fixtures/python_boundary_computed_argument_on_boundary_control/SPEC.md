# Fixture: python_boundary_computed_argument_on_boundary_control (a computed argument on the boundary)

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The predicate `n < -1` becomes `n <= -1` in `clamp`. The only test computes
its argument from integers it spells out:

```python
def test_edge():
    x = 1
    assert clamp(x - 2) == "ok"
```

The call is `clamp(-1)`: `"ok"` before the edit and `"low"` after it, so the
test fails on the edit.

## When

`ripr check` analyzes the diff against the Python preview adapter.

## Then

ripr reads the argument as `-1` (#17881): the changed boundary `n == -1` has
an input and the strong exact-value oracle observes it, so the finding is
`exposed`, the same as the literal call `clamp(-1)`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_limits.py:python_preview:7266d8f3 -> exposed
```

## Must Not

- Withhold the credit because the argument is an expression. This is the
  control for `python_boundary_computed_argument_no_exposed_credit`.
- Run any Python runtime; static preview evidence only.

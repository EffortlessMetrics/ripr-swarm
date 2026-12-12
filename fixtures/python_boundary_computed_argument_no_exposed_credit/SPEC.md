# Fixture: python_boundary_computed_argument_no_exposed_credit (a computed argument away from the boundary)

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The predicate `n < -1` becomes `n <= -1` in `clamp`. The only test computes
its argument from integers it spells out:

```python
def test_ok():
    x = 3
    assert clamp(x + 2) == "ok"
```

The call is `clamp(5)`. Both versions of the predicate are false at `5`, so
the test passes before and after the edit.

## When

`ripr check` analyzes the diff against the Python preview adapter.

## Then

ripr reads the argument as `5` (#17881): the strong exact-value oracle reaches
`clamp`, but no related input sits on the changed boundary `n == -1`, so the
finding is `weakly_exposed` and names the missing boundary input.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_limits.py:python_preview:7266d8f3 -> weakly_exposed
```

## Must Not

- Report the edit as `exposed`. Before #17881 the computed argument bound no
  input, the boundary rule did not engage, and the exact-value oracle alone
  credited the edit while the test passes on it.
- Run any Python runtime; static preview evidence only.

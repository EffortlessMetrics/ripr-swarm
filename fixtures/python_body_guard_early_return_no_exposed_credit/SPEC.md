# Fixture: python_body_guard_early_return_no_exposed_credit (assertions after a guarded early return)

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`return age >= 18` becomes `return age > 18` in `is_adult`. The only test
returns before its assertions unless an environment variable is set:

```python
def test_threshold(self):
    if not os.environ.get("RUN_SLOW_TESTS"):
        return
    self.assertTrue(is_adult(18))
    self.assertFalse(is_adult(17))
```

With the variable unset the test passes before and after the edit.

## When

`ripr check` analyzes the diff against the Python preview adapter.

## Then

ripr reads the guard as the body form of a conditional skip (#17881): nothing
in the test sets the condition, and every assertion comes after the guarded
`return`. With no other active test, the finding is `static_unknown` with the
`test_activation_unresolved` limit, and names the guard's line and condition.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_ages.py:python_preview:0cd29a02 -> static_unknown
```

## Must Not

- Report the edit as `exposed`. Before #17881 the two assertions credited it
  although the test returns before either runs.
- Run any Python runtime; static preview evidence only.

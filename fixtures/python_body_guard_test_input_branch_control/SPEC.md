# Fixture: python_body_guard_test_input_branch_control (a branch on a test input is not a guard)

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`return age >= 18` becomes `return age > 18` in `is_adult`. A parametrized
test branches on one of its own arguments and returns early in one branch:

```python
@pytest.mark.parametrize(("age", "expected"), [(18, True), (17, None)])
def test_threshold(age, expected):
    if expected is None:
        assert is_adult(age) is False
        return
    assert is_adult(age) is expected
```

The row `(18, True)` fails after the edit.

## When

`ripr check` analyzes the diff against the Python preview adapter.

## Then

The condition reads `expected`, a parameter of the test, so the branch is not
a body guard (#17881) and the finding keeps `exposed`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_ages.py:python_preview:0cd29a02 -> exposed
```

## Must Not

- Read a branch on a parameter, fixture or local of the test as a conditional
  skip and withhold the credit.
- Run any Python runtime; static preview evidence only.

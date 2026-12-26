# Fixture: python_body_guard_platform_branch_no_exposed_credit (assertions only under a platform branch)

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`return age >= 18` becomes `return age > 18` in `is_adult`. The only test
holds its assertions under a platform check:

```python
def test_threshold():
    if sys.platform == "plan9":
        assert is_adult(18) is True
        assert is_adult(17) is False
```

On any other platform the test asserts nothing and passes before and after
the edit.

## When

`ripr check` analyzes the diff against the Python preview adapter.

## Then

ripr reads the branch as the body form of a conditional skip (#17881): the
condition names nothing the test supplies, and no assertion sits outside it.
With no other active test, the finding is `static_unknown` with the
`test_activation_unresolved` limit, and names the guard's line and condition.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_ages.py:python_preview:0cd29a02 -> static_unknown
```

## Must Not

- Report the edit as `exposed`. Before #17881 the assertions credited it
  although they run on one platform only.
- Evaluate the condition; like a `skipif` condition it stays unread.
- Run any Python runtime; static preview evidence only.

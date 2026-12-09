# Fixture: python_class_pytestmark_skip_weakly_exposed

Spec: RIPR-SPEC-0238

## Given

`price` changes `return n * 3` to `return n * 4`. The only test is a method of `TestPrice`, whose class body sets `pytestmark = pytest.mark.skip(reason="backend retired")`. Pytest skips it, on the old and the new code.

## When

`cargo xtask fixtures python_class_pytestmark_skip_weakly_exposed`

## Then

The finding is `weakly_exposed` with `related_test_never_runs` evidence: a class-body `pytestmark` skip controls the class's tests like a `@pytest.mark.skip` on the class (rule 24, #17963).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> weakly_exposed
```

## Must Not

Credit the change as `exposed` through a test its class-body `pytestmark` skips.

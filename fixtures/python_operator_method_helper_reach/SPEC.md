# Fixture: python_operator_method_helper_reach

Spec: RIPR-SPEC-0028

Additional contract: #17472 slice 2 (python-semver `_cmp` shape).

## Given

`src/semverx/__init__.py` defines the module helper `_cmp(a, b)` and a class
`Version` whose `compare` method calls `_cmp`, and whose `__lt__` calls
`self.compare`. The only test asserts `Version(1) < Version(2)`. The diff
flips the sign `_cmp` returns; the real `test_lt` fails on the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The `<` operator runs `__lt__`, a same-class dunder entry of the calling
method `compare`, so the test relates to `_cmp` through the weak
`helper_owner_call` relation and the finding is `weakly_exposed`, with no
oracle credit.

```expected-classes
probe:src_semverx___init__.py:python_preview:e8af6aeb -> weakly_exposed
```

## Must Not

- Read `no_static_path` or ask for a test that calls `_cmp(` when a test
  reaches it through the class's operator.
- Credit the operator assertion as an oracle for the helper (`exposed`).
- Infer a runtime mutation result from static evidence.

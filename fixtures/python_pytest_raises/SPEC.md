# Fixture: python_pytest_raises

Spec: RIPR-SPEC-0028

Additional contract: #21437.

## Given

A Python production function changes an error-path predicate, and a pytest test
calls the changed owner inside `pytest.raises(...)`.

The fixture workspace enables the Python preview adapter explicitly:

```toml
[languages]
enabled = ["rust", "python"]
```

## When

```bash
cargo xtask fixtures python_pytest_raises
```

or:

```bash
ripr check \
  --root fixtures/python_pytest_raises/input \
  --diff fixtures/python_pytest_raises/diff.patch \
  --mode fast
```

## Then

The Python preview adapter:

- finds the `normalize_quantity` function owner,
- finds the pytest `test_rejects_zero_quantity` related test,
- records the `pytest.raises(...)` context manager as `broad_error` / `weak`,
- emits Python preview metadata,
- reads the finding as `exposed`: `0` is the input the edit turns, so following
  the test with each line shows its `pytest.raises` check pass with the new line
  and fail with the old one. Its control, the same kind of check on an input the
  edit does not turn, is `python_raise_guard_other_input_control`.

```expected-classes
probe:src_quantity.py:python_preview:9c7db092 -> exposed
```

## Must Not

- Execute pytest.
- Credit a `pytest.raises` check on an input that raises on both sides.
- Resolve imports or exception inheritance.
- Treat broad error evidence as gate authority.

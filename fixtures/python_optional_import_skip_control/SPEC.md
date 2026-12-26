# Fixture: python_optional_import_skip_control

Spec: RIPR-SPEC-0238

## Given

The test module imports `os` before defining `test_price`. A direct `pytest.skip(..., allow_module_level=True)` handles `ImportError`. The test checks `price(2) == 6`.

## When

The multiplier in `price` changes from three to four. Run `cargo xtask fixtures python_optional_import_skip_control`.

## Then

Importing `os` succeeds. The test runs and detects the change from six to eight. Rule 24 governs the result (#17963).

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> exposed
```

## Must Not

Treat a plain import of an always-present module as a conditional skip.

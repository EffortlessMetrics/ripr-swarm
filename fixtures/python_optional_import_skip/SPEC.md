# Fixture: python_optional_import_skip

Spec: RIPR-SPEC-0238

## Given

The test module imports `ripr_absent_17963` before defining `test_price`. A direct `pytest.skip(..., allow_module_level=True)` handles `ImportError`. The test checks `price(2) == 6`.

## When

The multiplier in `price` changes from three to four. Run `cargo xtask fixtures python_optional_import_skip`.

## Then

Pytest skips the module before collecting the test if the optional dependency is absent. The analyzer leaves collection unresolved with `test_activation_unresolved`. Rule 24 governs the result (#17963).

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> static_unknown
```

## Must Not

Credit an assertion that may never run, or claim that every environment skips the module.

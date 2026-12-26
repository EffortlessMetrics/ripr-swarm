# Fixture: python_imported_skip_mark_control

Spec: RIPR-SPEC-0238

## Given

The test imports `needs` from a workspace file as `required` and applies it to `test_price`. The test checks `price(2) == 6`.

## When

The multiplier in `price` changes from three to four. Run `cargo xtask fixtures python_imported_skip_mark_control`.

## Then

The imported mark uses literal `skipif(False)`. The test runs and detects the change from six to eight. Rule 24 governs the result (#17963).

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> exposed
```

## Must Not

Withhold credit for a literal inactive mark.

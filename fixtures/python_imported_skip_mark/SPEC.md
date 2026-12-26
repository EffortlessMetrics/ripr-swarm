# Fixture: python_imported_skip_mark

Spec: RIPR-SPEC-0238

## Given

The test imports `needs` from a workspace file as `required` and applies it to `test_price`. The test checks `price(2) == 6`.

## When

The multiplier in `price` changes from three to four. Run `cargo xtask fixtures python_imported_skip_mark`.

## Then

Pytest skips the test on both revisions. The imported mark leaves activation unresolved with `test_activation_unresolved`. Rule 24 governs the result (#17963).

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> static_unknown
```

## Must Not

Credit an assertion that may never run, or claim that every environment skips the module.

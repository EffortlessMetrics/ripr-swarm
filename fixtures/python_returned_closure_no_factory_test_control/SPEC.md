# Fixture: python_returned_closure_no_factory_test_control

Spec: RIPR-SPEC-0201

## Given

The same `make_safe` factory and the same diff inside its returned closure
`safe` as `python_returned_closure_factory_test_names_limitation`, but no test
relates to `make_safe`.

## When

`cargo xtask fixtures python_returned_closure_no_factory_test_control`

## Then

The finding is a plain `no_static_path` with no static limit: without a test
related to the enclosing function there is no route that may reach `safe`.

```expected-classes
probe:src_floats.py:python_preview:33c46e4b -> no_static_path
```

## Must Not

Name the enclosing-factory limitation without a witness test.

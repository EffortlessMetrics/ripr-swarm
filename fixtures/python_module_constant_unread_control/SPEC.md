# Fixture: python_module_constant_unread_control

Spec: RIPR-SPEC-0028

## Given

The same package as `python_module_constant_read_through_package`, but the
test imports only `VERSION`, which `__init__.py` defines itself, and nothing
it uses comes from `isoformat.py`.

## When

`cargo xtask fixtures python_module_constant_unread_control`

## Then

The finding keeps `no_static_path`: no test uses a name that the edited
module gives (#20580).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:clock_isoformat.py:python_preview:980afa9c -> no_static_path
```

## Must Not

- Relate a test to a module only because the test imports the same package.

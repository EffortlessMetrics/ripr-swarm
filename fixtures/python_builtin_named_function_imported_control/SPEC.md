# Fixture: python_builtin_named_function_imported_control

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

The same `aiolib.sum` owner as `python_builtin_call_not_module_function`. The test binds the name with `from aiolib import sum` and asserts `sum([1, 2, 3]) == 6`, so the bare call runs the module function.

## When

`aiolib.sum` changes to `return total + 1`. The assertion fails on the edit.

## Then

One `exposed` finding. The import binds `sum` in the test module, so the call is the owner and the exact-value credit stays.

Expected class (checked against `expected/check.json` by `check-fixture-contracts`):

```expected-classes
probe:src_aiolib___init__.py:python_preview:38724b8d -> exposed
```

## Must Not

Drop the relation because the owner shares its name with a builtin.

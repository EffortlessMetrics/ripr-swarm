# Fixture: python_builtin_call_not_module_function

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

A package `aiolib` defines a module function named `sum`. The test imports the package as `import aiolib as a`, calls `a.collect([1, 2, 3])` and asserts `sum(values) == 6`. The test module binds `sum` nowhere, so the bare call is the Python builtin.

## When

`aiolib.sum` changes to `return total + 1`. The test still passes, because it never runs `aiolib.sum`.

## Then

One `no_static_path` finding. The bare `sum(` in the test does not relate the test to the module function.

Expected class (checked against `expected/check.json` by `check-fixture-contracts`):

```expected-classes
probe:src_aiolib___init__.py:python_preview:38724b8d -> no_static_path
```

## Must Not

Report `exposed` or `weakly_exposed` from the builtin call, or report the change clean.

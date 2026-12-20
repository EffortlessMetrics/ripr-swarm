# Fixture: python_helper_imported_in_caller_body

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`pkg/_impl.py` defines `_wrapper`. `pkg/__init__.py` defines `cached`, which does `from ._impl import _wrapper` inside its own body and calls `_wrapper` from its nested `decorator` (the cachetools `cached` shape). The test imports `pkg.cached`, decorates a function with it and asserts on the cached results. No test calls `_wrapper` itself.

## When

`_wrapper`'s cache-hit check changes `if key in cache:` to `if key not in cache:`. The test fails on the edit.

## Then

One `static_unknown` finding with the `missing_import_graph` limit, naming `cached (pkg/__init__.py)` as the function of another module the test reaches the helper through, exactly as when `cached` imports `_wrapper` at module level (#19926).

Expected class (checked against `expected/check.json` by `check-fixture-contracts`):

```expected-classes
PLACEHOLDER
```

## Must Not

Report a silent `no_static_path` with "no test references `_wrapper(`", or grade the caller-side assertion as an observation of the helper.

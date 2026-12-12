# Fixture: python_module_qualified_helper_caller

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`pkg/matrix.py` defines `delta`. `pkg/diff.py` does `from pkg import matrix` and its own `delta` returns `matrix.delta(a, b, k=k)`. The test imports `pkg.diff.delta` and asserts `delta(10, 4) == 3`. No test calls `matrix.delta` itself.

## When

`matrix.delta` changes `scale = 1 + k` to `scale = 2 + k`. The test fails on the edit.

## Then

One `static_unknown` finding with the `missing_import_graph` limit, naming `delta (pkg/diff.py)` as the function of another module the test reaches the helper through.


Expected class (checked against `expected/check.json` by `check-fixture-contracts`):

```expected-classes
probe:pkg_matrix.py:python_preview:298f9b80 -> static_unknown
```

## Must Not

Report `no_static_path` with "no test references `delta(`", or grade the wrapper's assertion as an observation of the helper.

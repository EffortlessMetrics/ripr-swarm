# Fixture: python_module_qualified_helper_param_receiver

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The same `pkg/matrix.py` as `python_module_qualified_helper_caller`. `pkg/diff.py` imports `matrix` too, but `spread(matrix, a, b)` takes a parameter of that name and calls `matrix.delta(a, b)` on it. The test passes a `Fake()` whose `delta` returns `3`.

## When

`matrix.delta` in `pkg/matrix.py` changes `scale = 1 + k` to `scale = 2 + k`. The test still passes, because the wrapper never runs the module function.

## Then

One `no_static_path` finding. The parameter shadows the imported module inside the wrapper, so the attribute call makes no edge to the helper.


Expected class (checked against `expected/check.json` by `check-fixture-contracts`):

```expected-classes
probe:pkg_matrix.py:python_preview:298f9b80 -> no_static_path
```

## Must Not

Relate the test to the helper through the shadowed receiver.

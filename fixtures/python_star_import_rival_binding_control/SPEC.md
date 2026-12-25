# Fixture: python_star_import_rival_binding_control

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The same package as `python_star_import_rival_binding`, except that
`pkg/other.py` declares `__all__ = ["other"]`, so `from .other import *`
does not bind `limit` and the package's `limit` stays `pkg/core.py`'s. The
test `tests/test_core.py` does `from pkg import limit` and pins the boundary
at 10 with exact-value assertions.

## When

The sole diff changes `n >= 10` to `n > 10` on line 2 of `pkg/core.py`.

## Then

Exactly one finding is reported for line 2, owned by
`python:pkg/core.py::limit`, classified `exposed`.

```expected-classes
probe:pkg_core.py:python_preview:0403c8cd -> exposed
```

## Must Not

Withhold the re-export when the star source's literal `__all__` leaves
`limit` out; the rival case's non-promotion must come from the rival binding.

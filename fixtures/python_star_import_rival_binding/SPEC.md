# Fixture: python_star_import_rival_binding

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`pkg/__init__.py` re-exports `limit` from `pkg/core.py`
(`from .core import limit`) and then star-imports `pkg/other.py`
(`from .other import *`). `pkg/other.py` binds its own `limit` by an import
(`from .rival import limit`), so at runtime the star import replaces the
re-exported `limit` with `pkg/rival.py`'s. The test `tests/test_core.py` does
`from pkg import limit` and pins the boundary at 10 with exact-value
assertions.

## When

The sole diff changes `n >= 10` to `n > 10` on line 2 of `pkg/core.py`.

## Then

Exactly one finding is reported for line 2, owned by
`python:pkg/core.py::limit`, classified `weakly_exposed`. The star source may
bind `limit` by its own import, so the package re-export does not identify
`pkg/core.py`'s `limit` (#13737, #14035 review).

```expected-classes
probe:pkg_core.py:python_preview:0403c8cd -> weakly_exposed
```

## Must Not

Credit `from pkg import limit` to `pkg/core.py` because the star source has
no recorded *definition* of `limit`; an import or assignment there binds it
just the same. Do not promote this finding to `exposed`, erase it to read
clean, or bless a promoted golden past the independent honesty-corpus
oracle.

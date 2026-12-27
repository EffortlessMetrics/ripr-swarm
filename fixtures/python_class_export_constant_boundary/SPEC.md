# Fixture: python_class_export_constant_boundary

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

In the nested project `svc/a` (`svc/a/pyproject.toml`), `svc/a/pkg/core.py`
defines `LIMIT = 10_000` and `Pricing.discount`, whose comparison reads it.
`svc/a/pkg/__init__.py` re-exports the class (`from .core import Pricing`)
and binds its own `LIMIT = 20_000`. The test `svc/a/tests/test_pricing.py`
does `import pkg` and calls `Pricing().discount(pkg.LIMIT)` next to below-
and above-threshold calls; its exact-value assertion pins the owner's
boundary, but the constant it passes is the initializer's.

## When

The sole diff changes `amount > LIMIT` to `amount >= LIMIT` on line 6 of
`svc/a/pkg/core.py`.

## Then

Exactly one finding is reported for line 6, owned by
`python:svc/a/pkg/core.py::Pricing.discount`, classified `weakly_exposed`. A
package that only re-exports the owner's class is not the module that
defines `LIMIT`, so `pkg.LIMIT` binds no boundary value (#14035 review).

```expected-classes
probe:svc_a_pkg_core.py:python_preview:ccf4834d -> weakly_exposed
```

## Must Not

Read `pkg.LIMIT` as the defining module's constant because `pkg` re-exports
the class. Do not promote this finding to `exposed`, erase it to read clean,
or bless a promoted golden past the independent honesty-corpus oracle.

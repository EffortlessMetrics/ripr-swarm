# Fixture: python_class_export_constant_boundary_control

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The same project as `python_class_export_constant_boundary`, except that the
at-boundary test passes the literal `10_000` instead of `pkg.LIMIT`.

## When

The sole diff changes `amount > LIMIT` to `amount >= LIMIT` on line 6 of
`svc/a/pkg/core.py`.

## Then

Exactly one finding is reported for line 6, owned by
`python:svc/a/pkg/core.py::Pricing.discount`, classified `exposed`: the
method is reached through the class re-export and the literal pins the
boundary.

```expected-classes
probe:svc_a_pkg_core.py:python_preview:ccf4834d -> exposed
```

## Must Not

Withhold credit from the class re-export itself; the non-promotion of
`python_class_export_constant_boundary` must come from the constant's
identity, not from losing the method relation.

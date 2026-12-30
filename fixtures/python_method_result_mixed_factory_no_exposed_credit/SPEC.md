# Fixture: python_method_result_mixed_factory_no_exposed_credit

Spec: RIPR-SPEC-0238

## Given

The same predicate edit and assertion as
`python_method_result_module_factory_exposed`, but `parse` returns
`Version(int(text))` on one path and `Draft()` on the other, so the receiver
may be a `Draft`, whose `bump_pre` the edit does not touch.

## When

`cargo xtask fixtures python_method_result_mixed_factory_no_exposed_credit`

## Then

The finding stays `weakly_exposed`: no `strong_oracle_observes_owner_method_result`
credit (#18216).

```expected-classes
probe:src_ver.py:python_preview:89036195 -> weakly_exposed
```

## Must Not

Bind the receiver to `Version` when the factory may return another class.

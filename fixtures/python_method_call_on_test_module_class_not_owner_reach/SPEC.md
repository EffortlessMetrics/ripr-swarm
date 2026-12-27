# Fixture: python_method_call_on_test_module_class_not_owner_reach

Spec: RIPR-SPEC-0028

Additional contract: #17644; RIPR-SPEC-0108 (honesty corpus).

## Given

A Django-style `StatusView.get` changes its unhealthy status from `500` to
`503`. The tests never call `StatusView.get`: `test_unrelated_client_get`
calls `FakeClient().get("/")`, where `FakeClient` is a plain class the test
module defines with its own `get`, and asserts `response.status_code == 200`.
The real tests pass on the edit (the django-health-check shape from the
sweep).

## When

Analyze the committed change in `diff.patch`.

## Then

The `.get(` call on the test-module class does not relate the test to
`StatusView.get`, so nothing credits the change: the finding is
`weakly_exposed` through the file-stem relation only, not `exposed`.

```expected-classes
probe:app_views.py:python_preview:50193bab -> weakly_exposed
```

## Must Not

- Read `FakeClient().get(...)` as a call of `StatusView.get`.
- Credit `response.status_code` as observing the changed `status_code`.

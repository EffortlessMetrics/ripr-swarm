# Fixture: python_method_call_on_test_module_class_owner_test_control

Spec: RIPR-SPEC-0028

Additional contract: #17644; RIPR-SPEC-0108 (honesty corpus).

## Given

The same view, edit and `FakeClient` test as
`python_method_call_on_test_module_class_not_owner_reach`, plus
`test_unhealthy_view`, which builds `view = StatusView(False)` and asserts
`view.get(None) == {"status": 500}`. That test fails on the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `exposed` through the bound-receiver branch: excluding the
test-module class's calls does not hide a real call of the owner.

```expected-classes
probe:app_views.py:python_preview:50193bab -> exposed
```

## Must Not

- Drop the relation of a test that calls the owner method on its own class.

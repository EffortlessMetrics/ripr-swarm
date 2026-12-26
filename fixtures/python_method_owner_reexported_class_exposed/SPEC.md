# Fixture: python_method_owner_reexported_class_exposed

Spec: RIPR-SPEC-0028

Additional contract: #15967; RIPR-SPEC-0108 (honesty corpus).

## Given

The same `pkg.manager.Manager.is_blocked` edit as
`python_method_owner_same_named_class_other_module_weak`, but the test
imports the owner's class through the package re-export,
`from pkg import Manager`. The test fails on the original line
(`len([]) >= 0` is `True`) and passes on the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding reads `exposed`: the package's `__init__.py` re-exports the
owner's class, so the constructed receiver is the owner's instance and the
strong oracle observes the changed return.

```expected-classes
probe:src_pkg_manager.py:python_preview:ae1c0825 -> exposed
```

## Must Not

- Withhold the owner's class identity because the import names the package
  instead of the defining module.
- Infer a runtime mutation result from static evidence.

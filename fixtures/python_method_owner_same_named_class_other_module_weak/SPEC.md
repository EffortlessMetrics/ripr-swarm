# Fixture: python_method_owner_same_named_class_other_module_weak

Spec: RIPR-SPEC-0028

Additional contract: #15967; RIPR-SPEC-0108 (honesty corpus).

## Given

The changed owner `pkg.manager.Manager.is_blocked` (re-exported by
`src/pkg/__init__.py`) turns `>=` into `>`. The only test imports a
different class of the same name, `from rival import Manager`, where
`src/rival/__init__.py` defines its own `Manager.is_blocked` that returns
`False`. The test constructs that `Manager` and pins
`pm.is_blocked(0) is False` with a strong oracle. The real test passes on
the edit and on the original line, because `pkg.manager.Manager.is_blocked`
never runs.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`. A receiver is the owner's instance only
when its class is imported from the owner's module or from a package whose
`__init__.py` re-exports the owner's class. `rival` is neither, so the
class name and method name match by coincidence only.

```expected-classes
probe:src_pkg_manager.py:python_preview:ae1c0825 -> weakly_exposed
```

## Must Not

- Credit `exposed` because the imported class has the owner class's name.
- Infer a runtime mutation result from static evidence.

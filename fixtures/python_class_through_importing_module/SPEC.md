# Fixture: python_class_through_importing_module

Spec: RIPR-SPEC-0028

Additional contract: #21329.

## Given

`app/writer.py` defines `Writer`. `app/http.py` only imports it
(`from .writer import Writer`), and the test builds `http.Writer()` after
`from app import http`. The test fails on the original line (`0 >= 0` is
`True`) and passes on the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding reads `exposed`: `app/http.py` binds the name `Writer` once, to
the owner's class, so the test builds the owner's instance and checks the
changed return exactly.

```expected-classes
probe:app_writer.py:python_preview:8ab05584 -> exposed
```

## Must Not

- Report that no test reaches the change.
- Follow a module that binds the name to anything else, or that its package
  may replace.
- Infer a runtime mutation result from static evidence.

# Fixture: python_doctest_glob_skipped_text

Spec: RIPR-SPEC-0238

## Given

The only text doctest calling `double` invokes `pytest.skip` first. The Python smoke test imports its module.

## When

The function changes its return multiplier from two to three.

## Then

The doctest skips on both revisions, and the change has no test path to the function.

```expected-classes
probe:pkg_core.py:python_preview:62183ef8 -> no_static_path
```

## Must Not

Report that the skipped prompt reached the changed function.

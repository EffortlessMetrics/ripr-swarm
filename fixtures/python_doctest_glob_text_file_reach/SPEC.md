# Fixture: python_doctest_glob_text_file_reach

Spec: RIPR-SPEC-0238

Additional contract: #17649 (bidict `docs/*.rst` doctest shape).

## Given

`pyproject.toml` sets `addopts = "--doctest-glob=docs/*.rst"`, so a bare
`pytest` run collects the `>>>` examples of `docs/usage.rst`. That file
imports `double` with `>>> from pkg.core import double` and checks
`>>> double(5)` against `10`. The only test file imports the module and
asserts nothing about `double`. The diff changes `double` to return
`x * 3`; the real `docs/usage.rst` doctest fails on the edit.

A second file, `docs/guides/usage.rst`, contains the same prompt at the same line.

## When

Analyze the committed change in `diff.patch`.

## Then

The text-file example reaches `double` as an opaque doctest comparison, so
the finding abstains (`static_unknown`, `opaque_custom_assertion_helper`)
and identifies line 5 in each real text file independently.

```expected-classes
probe:pkg_core.py:python_preview:62183ef8 -> static_unknown
```

## Must Not

- Read `no_static_path` or ask for a test that calls `double(` when a
  collected text-file doctest already calls it.
- Credit the text-file example as an exact-value oracle: its examples share
  a namespace and are not evaluated.
- Infer a runtime mutation result from static evidence.

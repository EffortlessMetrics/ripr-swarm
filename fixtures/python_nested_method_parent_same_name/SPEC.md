# Fixture: python_nested_method_parent_same_name

Spec: RIPR-SPEC-0238

## Given

`src/pkg/core.py` defines a module function `render` and a class `Box` whose
method `render` defines and calls the nested function `_name`. The diff flips
`kind == str` to `kind != str` inside `Box.render._name`. The only test
imports the module function `render` and asserts its results; no test runs
`Box.render`.

## When

```bash
ripr check --root fixtures/python_nested_method_parent_same_name/input --diff fixtures/python_nested_method_parent_same_name/diff.patch
```

## Then

The changed predicate reads `no_static_path`: nothing reaches `Box.render`, so
nothing reaches its nested `_name`.

```expected-classes
probe:src_pkg_core.py:python_preview:70c85690 -> no_static_path
```

## Must Not

Relate `test_render` to `Box.render._name` because the test calls a bare
`render(...)`: that call runs the module function, a different entity from
the method `Box.render` (#19074). The paired control is
`python_nested_module_parent_control`.

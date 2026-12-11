# Fixture: python_nested_module_parent_control

Spec: RIPR-SPEC-0238

## Given

`src/pkg/core.py` defines a module function `render` that defines and calls
the nested function `_name`. The diff flips `kind == str` to `kind != str`
inside `render._name`. The only test imports `render` and asserts both of its
results.

## When

```bash
ripr check --root fixtures/python_nested_module_parent_control/input --diff fixtures/python_nested_module_parent_control/diff.patch
```

## Then

The changed predicate reads `exposed` with `test_render` related: the test
calls the module-level enclosing function, which calls `_name`, and asserts the
value `_name` returns.

```expected-classes
probe:src_pkg_core.py:python_preview:5bc824ae -> exposed
```

## Must Not

Lose this reach when a nested function's parent is matched by its qualified
name. This is the control for `python_nested_method_parent_same_name`
(#19074), where the same test must not reach a nested function inside the
method `Box.render`.

# Fixture: python_nested_in_method_not_module_function_test

Spec: RIPR-SPEC-0028

## Given

`Box.render._name` is a function nested inside the method `Box.render`. Its
comparison changes from `kind == str` to `kind != str`. The module also defines
a module-level function `render`. The only test imports and calls that module
function, `from pkg.core import render`. No test runs `Box.render`.

## When

`cargo xtask fixtures python_nested_in_method_not_module_function_test`

## Then

The nested function has no related test and reads `no_static_path`. Nested
reach through the parent (#12141) matches a bare parent name only for a
function nested in a module-level function. Here the parent is a method, and
`render(...)` names a different entity (#19074).

## Must Not

Credit `exposed` (`strong_oracle_observes_owner_name`) from the module
function's test. The RIPR-SPEC-0108 honesty corpus independently forbids
promotion.

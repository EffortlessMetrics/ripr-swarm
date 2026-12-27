# Fixture: python_method_result_module_factory_exposed

Spec: RIPR-SPEC-0238

## Given

`Version.bump_pre(token)` takes its `"1"` arm when `token == ""`. The diff
changes the predicate to `token != ""`. The test asserts
`parse("5").bump_pre("") == Version(5, "1")`; `parse` is an undecorated
module-level function of the same file whose only `return` is
`Version(int(text))`. Real `pytest` fails after the edit.

## When

`cargo xtask fixtures python_method_result_module_factory_exposed`

## Then

The finding is `exposed` with `alignment_reason`
`strong_oracle_observes_owner_method_result`: the receiver is an instance of
the owner's class because the factory returns only a direct construction of
it (#18216).

```expected-classes
probe:src_ver.py:python_preview:89036195 -> exposed
```

## Must Not

Leave the receiver unbound because it is built by a factory function.

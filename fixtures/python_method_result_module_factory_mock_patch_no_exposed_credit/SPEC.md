# Fixture: python_method_result_module_factory_mock_patch_no_exposed_credit

Spec: RIPR-SPEC-0238

## Given

`Version.bump_pre(token)` takes its `"1"` arm when `token == ""`. The diff
changes the predicate to `token != ""`. The test asserts
`parse("5").bump_pre("") == Version(5, "1")`; `parse` is an undecorated
module-level function of the same file whose only `return` is
`Version(int(text))`. The source module imports `unittest.mock.patch` and
ends with `patch.object(Version, "bump_pre", ...).start()`, so the method the
test calls is replaced at import. Real `pytest` passes on the mutant.

## When

`cargo xtask fixtures python_method_result_module_factory_mock_patch_no_exposed_credit`

## Then

The finding is not `exposed`: a source module that can run mock's `patch`
against its own names is opaque, so the factory binds nothing (#18216, #18112).

```expected-classes
probe:src_ver.py:python_preview:89036195 -> weakly_exposed
```

## Must Not

Credit the factory receiver when the source module can rebind the class's
methods through `unittest.mock.patch`.

# Fixture: python_installed_package_unique_name_exposed

Spec: RIPR-SPEC-0028

Governing issue: #17879.

## Given

Project `svc/a` is installable and holds `liba/core.py`, the changed owner.
`svc/b/tests/test_core.py` imports `liba.core`. No other workspace file has
a path that ends with that name.

## When

`cargo xtask fixtures python_installed_package_unique_name_exposed`

## Then

Exactly one finding, `exposed`. With `svc/a` installed, the native test
passes on the old `limit` and fails on the new one.

## Must Not

Lose the credit of #17534: only another file that may answer to the name
withholds it. This is the control of
`python_installed_package_path_rival_weak`.

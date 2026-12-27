# Fixture: python_installed_package_path_rival_weak

Spec: RIPR-SPEC-0028

Governing issue: #17879.

## Given

Project `svc/a` is installable and holds `liba/core.py`, the changed owner.
Project `svc/b` sets pytest `pythonpath = ["lib"]` and ships its own
`lib/liba/core.py`. `svc/b/tests/test_core.py` imports `liba.core`, which a
pytest run in `svc/b` resolves to that copy, ahead of the install.

## When

`cargo xtask fixtures python_installed_package_path_rival_weak`

## Then

Exactly one finding, `weakly_exposed`. The native test passes on the old and
on the new `limit` of `svc/a`: it never loads that file.

## Must Not

Report `exposed`: another workspace file whose path ends with the installed
name may answer to it, so the name does not identify the owner. The control
is `python_installed_package_unique_name_exposed`.

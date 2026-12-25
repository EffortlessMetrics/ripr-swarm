# Fixture: python_conditional_def_skipped_by_conftest

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`drive` is defined only under `if sys.platform == "win32":`. The test asserts its
exact result, and the `conftest.py` above the test
skips it on another platform. There it does not run at all, with any body of
`drive`.

## When

The exact diff is analyzed.

## Then

The finding reads `static_unknown` and says that `drive` may not be defined and
that no test is shown to fail without it.

## Must Not

Read `exposed`: the exact assertion does not run where the definition is missing.

Refs #20409.

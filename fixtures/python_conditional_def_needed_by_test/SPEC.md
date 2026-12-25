# Fixture: python_conditional_def_needed_by_test

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`drive` is defined only under `if sys.platform == "win32":`. The test asserts its
exact result, and the `conftest.py` above the test
skips nothing. Where `drive` is missing, the test fails.

## When

The exact diff is analyzed.

## Then

The finding reads `exposed`: the test runs on every platform and pins the result.

## Must Not

Withdraw credit because of a fixture that cannot end the test.

Refs #20409.

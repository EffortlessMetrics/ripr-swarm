# Fixture: python_conditional_def_guarded_test

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`drive` is defined only under `if sys.platform == "win32":`, and the test asks
`hasattr(tool, "drive")` first. On another platform the test passes with any
body of `drive`.

## When

The exact diff is analyzed.

## Then

The finding reads `static_unknown` and says that `drive` may not be defined and
that no test is shown to fail without it.

## Must Not

Read `exposed`: where the block does not run, the assertion does not run either.

Refs #20409.

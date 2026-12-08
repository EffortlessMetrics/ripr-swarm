# Fixture: rust_clamped_argument_invisible_input

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17347

## Given

`pub fn to_level(n: usize) -> Option<usize>` changes from `level(n)` to
`level(n.min(4))`. The owner calls another function, so the whole-body fold
cannot read it. The unit test asserts `to_level(1) == Some(1)` and
`to_level(3) == Some(3)`. At both inputs `n.min(4)` equals `n`, so the test
passes on the old and the new code.

## When

`cargo xtask fixtures rust_clamped_argument_invisible_input` runs the public
diff analyzer.

## Then

The return-value finding is not `exposed`. Infection reads `weak`: the change
is confined to one integer operand over the owner's own parameter, and that
operand folds to the same value on both versions at every asserted input.

## Must Not

- Read an operand whose parameter is rebound, `mut`, of an unrecognized or
  mixed integer width, or an operand that calls or casts. Those keep today's
  reading.

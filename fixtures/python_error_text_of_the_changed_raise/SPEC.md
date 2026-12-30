# Fixture: python_error_text_of_the_changed_raise

Spec: RIPR-SPEC-0238

## Given

`reserve` raises `ValueError("invalid count")` in two places. The edit gives
the second one another text. A test calls `reserve(5, 0)` and compares the
text of the caught error with `invalid count`; it then checks only the class
for `reserve(5, 0)`.

## When

`cargo xtask fixtures python_error_text_of_the_changed_raise`

## Then

The one finding is `exposed`: that call ends in the changed `raise`.

## Must Not

Take the credit away. The test fails after the edit.

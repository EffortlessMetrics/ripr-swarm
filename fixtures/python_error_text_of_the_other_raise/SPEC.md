# Fixture: python_error_text_of_the_other_raise

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`reserve` raises `ValueError("invalid count")` in two places. The edit gives
the second one another text. A test calls `reserve(5, 9)` and compares the
text of the caught error with `invalid count`; it then checks only the class
for `reserve(5, 0)`.

## When

`cargo xtask fixtures python_error_text_of_the_other_raise`

## Then

The one finding is `weakly_exposed`: that call ends in the first `raise`
(#22040).

## Must Not

Report `exposed`. Every test passes before and after the edit.

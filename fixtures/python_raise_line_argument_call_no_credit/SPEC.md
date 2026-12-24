# Fixture: python_raise_line_argument_call_no_credit

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`check` changes the literal message of its `raise ValueError(...)` from
`retries must be non-negative` to `retries must not be negative`. The only
error test is `with pytest.raises(ValueError, match="invalid literal"):
check(int("x"))`: `int("x")` raises its own `ValueError` before `check` runs,
and the pattern matches neither the old nor the new message. A success test
asserts an exact return value.

## When

`cargo xtask fixtures python_raise_line_argument_call_no_credit`

## Then

The one finding is an error-path finding that reads `weakly_exposed`, naming
the argument evaluated first and the message
`retries must not be negative` (#19721). Real pytest passes both before and
after the edit.

## Must Not

Report `exposed`. Before #19721 the argument-raise gate (#18850) read only a
changed guard, so a changed raise line kept the strong
`exact_error_variant` credit. The governed RIPR-SPEC-0108 honesty corpus
independently forbids that promotion.

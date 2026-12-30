# Fixture: python_guarded_print_captured

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`check` prints a line under a loop and an `if`, and returns a status. A test asserts the status and then compares the captured output with `"Refused a.key\n"`.

## When

The printed text changes from `Rejected` to `Refused`. The second assertion passes only on the new version.

## Then

One `exposed` finding. This is the control for `python_guarded_print_not_in_result`: a test that captures the output keeps the credit (#17962).

## Must Not

Withhold credit because the owner's result does not carry the printed text.

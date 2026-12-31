# Fixture: python_guarded_print_not_in_result

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`check` prints a line under a loop and an `if`, and returns a status. A test asserts `check(["a.key"]) == 1` and never reads the output.

## When

The printed text changes from `Rejected` to `Refused`. Both versions return `1`, so the test passes on both.

## Then

One `weakly_exposed` finding (#17962).

## Must Not

Credit the assertion on the status because it names the owner. That reads `exposed` for a change the test does not notice.

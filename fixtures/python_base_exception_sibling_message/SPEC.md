# Fixture: python_base_exception_sibling_message

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

The test checks the `BaseException` raised for 10 and matches its message,
`too large`. The other raise handles negative inputs.

## When

The negative-input message changes from `at least zero` to `at most zero`.

## Then

The single error-path finding reads `weakly_exposed`. The test still passes
on both versions because the edit leaves the message it checks unchanged.

## Must Not

Credit the sibling exception assertion as `exposed` for the edited raise.

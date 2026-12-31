# Fixture: python_raise_two_arguments_telling_match

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`read_statement` changes the message of `raise StatementError("...", text)`
from `invalid statement` to `wrong statement`. The class builds its text from
both arguments. The message check is `match="invalid statement"`, which only
the old message satisfies.

## When

`cargo xtask fixtures python_raise_two_arguments_telling_match`

## Then

The finding stays `exposed`: the test fails after the edit (#22772).

## Must Not

Withhold the credit because the raise has a second argument.

# Fixture: python_raise_two_arguments_shared_match

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`read_statement` changes the message of `raise StatementError("...", text)`
from `invalid statement` to `wrong statement`. The class builds its text from
both arguments. The only message check is `match="statement"`, which both
messages satisfy.

## When

`cargo xtask fixtures python_raise_two_arguments_shared_match`

## Then

The one finding is `weakly_exposed`: the pattern fits inside both messages,
whatever the other argument adds around them (#22772).

## Must Not

Report `exposed`. Both tests pass before and after the edit.

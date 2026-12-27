# Fixture: python_constructor_raise_argument_call_no_credit

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`Config.__init__` changes its negative-retries raise message from
`retries must be non-negative` to `retries must not be negative`. The
unchanged test builds the class inside
`pytest.raises(ValueError, match="invalid literal")` as
`Config(retries=int("x"))`. `int("x")` raises that error before the
constructor runs.

## When

`cargo xtask fixtures python_constructor_raise_argument_call_no_credit`

## Then

The one finding remains `weakly_exposed`. Building the class inside the
exception body is not credit for the constructor's changed raise when
every strong error assertion expects a message the owner never raises
and its body passes a call result as an argument (#18220 review, the
#18850 argument-raise gate).

## Must Not

Report `exposed` or `strong_oracle_observes_constructor_call` credit for
this shape. The governed RIPR-SPEC-0108 honesty corpus independently
forbids that promotion.

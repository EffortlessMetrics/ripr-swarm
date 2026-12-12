# Fixture: python_fstring_message_pin_no_exposed_credit

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`clip` changes `non-negative` to `nonnegative` in the f-string message of a
multi-line `raise ValueError(` whose message line also closes the call. The
only message oracle is `pytest.raises(ValueError, match="end must be -1")`,
a literal prefix that matches the old and the new message alike; a success
test asserts an exact return value.

## When

`cargo xtask fixtures python_fstring_message_pin_no_exposed_credit`

## Then

The one finding is an error-path finding that stays `weakly_exposed`: the
pattern matches inside a literal run of both messages, whatever `{end}` is, so
it pins only the exception class (#17760).

## Must Not

Report `exposed`. Before #17760 the f-string message and the same-line
closing `)` both skipped the message gate (the wcwidth `clip` instance). The
governed RIPR-SPEC-0108 honesty corpus independently forbids that promotion.

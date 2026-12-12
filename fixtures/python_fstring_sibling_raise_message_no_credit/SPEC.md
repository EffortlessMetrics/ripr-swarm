# Fixture: python_fstring_sibling_raise_message_no_credit

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`parse` changes the f-string message of its second `raise ValueError(...)`
from `f"{version} is not valid version string"` to
`f"{version} is not a valid version string"`. The only message oracle is
`pytest.raises(ValueError, match="maximum length")`, which pins the OTHER
raise (`f"{version} exceeds maximum length"`); a success test asserts an
exact return value.

## When

`cargo xtask fixtures python_fstring_sibling_raise_message_no_credit`

## Then

The one finding is an error-path finding that stays `weakly_exposed`: no
match of the pattern can cover a literal character of either message, so it
observes a different raise and does not tell the two messages apart (#17760).

## Must Not

Report `exposed`. Before #17760 an f-string message skipped the message
gates, and the sibling pattern read as a strong `exact_error_variant` oracle
for the changed raise (the python-semver `Version.parse` instance). The
governed RIPR-SPEC-0108 honesty corpus independently forbids that promotion.

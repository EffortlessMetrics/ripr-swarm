# Fixture: python_callee_and_other_class_raise_no_credit

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`clip` changes the f-string message of its only `raise ValueError(...)` from
`f"end must be -1 or a non-negative index, got {end}"` to
`f"end must be -1 or a nonnegative index, got {end}"`. Its related tests
assert `pytest.raises(ValueError, match="Cursor left movement")`, which pins a
raise in the callee `_paint`, and `pytest.raises(IndexError, match=...)`,
which never catches a `ValueError`; a success test asserts an exact return
value.

## When

`cargo xtask fixtures python_callee_and_other_class_raise_no_credit`

## Then

The one finding is an error-path finding that stays `weakly_exposed`: the
`match=` pattern can cover no literal character of either message, so it
observes a different raise, and the `IndexError` assertion observes another
exception class (#17580).

## Must Not

Report `exposed`. Before #17580 a matches-neither pattern was read only when
the owner held a sibling `raise` (the wcwidth `clip` instance has one raise and
pins its painter's raises), and any assertion on another exception class kept
the strong `exact_error_variant` credit (the python-semver `Version.parse`
instance). The governed RIPR-SPEC-0108 honesty corpus independently forbids
that promotion.

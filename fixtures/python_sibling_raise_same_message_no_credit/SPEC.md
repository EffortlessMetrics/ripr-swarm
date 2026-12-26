# Fixture: python_sibling_raise_same_message_no_credit

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`check` changes the literal message of its negative-input `raise ValueError(...)`
from `negative value: must be at least zero` to
`negative value: must be at most zero`. An unchanged sibling raise in the same
owner still carries the old message. The only strong related test uses
`assertRaisesRegex(ValueError, "at least zero", lambda: check(int("10")))`: its
input is intentionally opaque to static analysis, so static evidence cannot
establish whether the owner call reaches the edited negative-input raise or the
unchanged large-input sibling.

## When

`cargo xtask fixtures python_sibling_raise_same_message_no_credit`

## Then

The one finding is an error-path finding that stays `weakly_exposed` with
missing discriminator `message "negative value: must be at most zero"`: the
literal pattern matches the old message and rejects the new message, but an
unchanged sibling raise still carries the old message and static evidence does
not place the assertion's owner call at the edited raise (#17016).

## Must Not

Report `exposed`. Before #17016 the stale sibling-readable pattern read as a
strong `exact_error_variant` oracle for the edited raise even when the call
could pass through the unchanged sibling. The governed RIPR-SPEC-0108 honesty
corpus independently forbids that promotion.

# Fixture: python_sibling_raise_message_pattern_no_credit

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`one` changes the literal message of its last `raise ValueError(...)` from
`too few items (expected 1)` to `too few items (expected 2)`. The unchanged
tests pin that raise only with a bare `assertRaises(ValueError, ...)`; a
separate `assertRaisesRegex(ValueError, "got 0, 1, and more", ...)` pins the
message of a DIFFERENT raise of the same function, and a success test asserts
an exact return value.

## When

`cargo xtask fixtures python_sibling_raise_message_pattern_no_credit`

## Then

The one finding is an error-path finding that stays `weakly_exposed` with
missing discriminator `message "too few items (expected 2)"`: the sibling
pattern matches neither the old nor the new message of the changed raise, so
it pins another raise and does not tell the two messages apart (#16972).

## Must Not

Report `exposed`. Before #16972 the sibling `assertRaisesRegex` read as a
strong `exact_error_variant` oracle for the changed raise, and the finding was
credited to the success test. The governed RIPR-SPEC-0108 honesty corpus
independently forbids that promotion.

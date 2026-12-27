# Fixture: python_membership_computed_operand

Spec: RIPR-SPEC-0238

## Given

The unchanged `authored-py-pytest-ordinal` verdict-corpus subject (the
humanize `ordinal` shape). Its retained tests pass `1`, `22` and `11`; no input
evaluates to `13` through `value % 100`. The source case is
`fixtures/python-verdict-corpus/cases/py-membership-computed-operand-unpassed.json`.

## When

The original corpus diff adds `13` to the literal collection of
`value % 100 in (11, 12)`. The fixture input is the after-edit tree; its
retained tests are unchanged.

## Then

The changed owner has one `weakly_exposed` finding that names the missing case
`value%100 == 13`. The corpus runtime truth is `not_discriminated`: every test
passes on both versions, although `ordinal(13)` now returns `"13th"` instead of
`"13rd"` (#18094).

## Must Not

Promote the changed owner to `exposed` because the strong exact-value rows call
`ordinal` and one passes `11`, a member kept on both sides, or report a clean
result. RIPR-SPEC-0108 independently enforces the finding count, weak class,
owner and `must_not_promote`, even if generated goldens are re-blessed.

## Repair Card

The weak finding carries one `direct` Python repair card: the strong
exact-value rows observe `ordinal` by name, and the card names the missing
discriminator `value%100 == 13`, which a case such as
`ordinal(13) == "13th"` would exercise. The repair-card
inventory pins it as `("python_membership_computed_operand", Direct, 1)`.

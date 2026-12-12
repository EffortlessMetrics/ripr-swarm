# Golden Output Changes

## Pending — javascript_rounding_wrap_fractional_input_exposed (1)

Reason:
RIPR-SPEC-0248 and RIPR-SPEC-0108: a rounding call wrapped around a whole tested value is not discriminated, with a fractional control (#17778)

The fixture input holds the post-edit source (re-blessed 2026-12-09).

Command:
`cargo xtask goldens bless javascript_rounding_wrap_fractional_input_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_rounding_wrap_fractional_input_exposed (2)

Reason:
RIPR-SPEC-0108: explain related test matches when ripr cannot name a test that would notice the change (#17440 item 6)

Command:
`cargo xtask goldens bless javascript_rounding_wrap_fractional_input_exposed --reason "..."`

Updated:
- `expected/human.txt`

## Pending — javascript_rounding_wrap_fractional_input_exposed (3)

Reason:
RIPR-SPEC-0122: name the selected preview verdict on the State line and retain its advisory scope (#17440).

Command:
`cargo xtask goldens bless javascript_rounding_wrap_fractional_input_exposed --reason "..."`

Updated:
- `expected/human.txt`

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
RIPR-SPEC-0224: exposed finding with abstaining headline no longer says no discriminating test identified (#17145)

Command:
`cargo xtask goldens bless javascript_rounding_wrap_fractional_input_exposed --reason "..."`

Updated:
- `expected/human.txt`

## Pending — javascript_rounding_wrap_fractional_input_exposed (3)

Reason:
RIPR-SPEC-0122: the no-related-test headline says in plain words that ripr found no test that checks the change (#12907)

Command:
`cargo xtask goldens bless javascript_rounding_wrap_fractional_input_exposed --reason "..."`

Updated:
- `expected/human.txt`

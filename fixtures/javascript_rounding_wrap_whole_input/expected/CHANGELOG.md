# Golden Output Changes

## Pending — javascript_rounding_wrap_whole_input (1)

Reason:
RIPR-SPEC-0248 and RIPR-SPEC-0108: a rounding call wrapped around a whole tested value is not discriminated, with a fractional control (#17778)

The fixture input holds the post-edit source (re-blessed 2026-12-09).

Command:
`cargo xtask goldens bless javascript_rounding_wrap_whole_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_rounding_wrap_whole_input (2)

Reason:
RIPR-SPEC-0082: preview note wording (#17751)

Command:
`cargo xtask goldens bless javascript_rounding_wrap_whole_input --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_rounding_wrap_whole_input (3)

Reason:
RIPR-SPEC-0002: #17731 item 5, the withheld repair-start reason names JavaScript for a JavaScript finding (human text only)

Command:
`cargo xtask goldens bless javascript_rounding_wrap_whole_input --reason "..."`

Updated:
- `expected/human.txt`

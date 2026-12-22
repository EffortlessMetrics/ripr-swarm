# Golden Output Changes

## Pending — rust_float_pin_digit_run_not_credited (1)

Reason:
RIPR-SPEC-0094: a float literal's digit runs are not tokens of the changed expression, so a pin sharing only a digit run is not credited (#20083)

Command:
`cargo xtask goldens bless rust_float_pin_digit_run_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

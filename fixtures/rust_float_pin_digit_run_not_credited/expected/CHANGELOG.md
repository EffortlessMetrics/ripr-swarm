# Golden Output Changes

## Pending — rust_float_pin_digit_run_not_credited (1)

Reason:
RIPR-SPEC-0094: a digit run of the changed expression inside a pinned float of a different value does not confirm, so a pin sharing only a digit run is not credited (#20083)

Command:
`cargo xtask goldens bless rust_float_pin_digit_run_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

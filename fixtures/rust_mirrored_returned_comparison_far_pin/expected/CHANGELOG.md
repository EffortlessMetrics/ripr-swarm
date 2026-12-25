# Golden Output Changes

## Pending — rust_mirrored_returned_comparison_far_pin (1)

Reason:
RIPR-SPEC-0226: a mirrored returned comparison reads as its plain spelling, so a far pin does not credit the return value (#19481)

Command:
`cargo xtask goldens bless rust_mirrored_returned_comparison_far_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

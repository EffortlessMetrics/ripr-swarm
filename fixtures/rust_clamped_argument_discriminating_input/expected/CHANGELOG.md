# Golden Output Changes

## Pending — rust_clamped_argument_discriminating_input (1)

Reason:
RIPR-SPEC-0197: an input-conditional std clamp asserted at a separating input stays exposed (#17347)

Command:
`cargo xtask goldens bless rust_clamped_argument_discriminating_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

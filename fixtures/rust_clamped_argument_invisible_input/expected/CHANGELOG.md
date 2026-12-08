# Golden Output Changes

## Pending — rust_clamped_argument_invisible_input (1)

Reason:
RIPR-SPEC-0197: an input-conditional std clamp on an argument equal at every asserted input is not exposed (#17347)

Command:
`cargo xtask goldens bless rust_clamped_argument_invisible_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

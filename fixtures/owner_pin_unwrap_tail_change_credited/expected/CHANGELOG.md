# Golden Output Changes

## Pending — owner_pin_unwrap_tail_change_credited (1)

Reason:
RIPR-SPEC-0197: a value-collapsing step around the changed part of a tail refuses the exact pin (#17872)

Command:
`cargo xtask goldens bless owner_pin_unwrap_tail_change_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

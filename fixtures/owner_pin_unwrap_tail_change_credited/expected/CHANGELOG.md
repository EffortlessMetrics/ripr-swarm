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

## Pending — owner_pin_unwrap_tail_change_credited (2)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless owner_pin_unwrap_tail_change_credited --reason "..."`

Updated:
- `expected/human.txt`

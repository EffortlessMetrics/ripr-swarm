# Golden Output Changes

## Pending — same_method_other_receiver_inline_constructor (1)

Reason:
RIPR-SPEC-0197: #17875 inline constructor receiver control

Command:
`cargo xtask goldens bless same_method_other_receiver_inline_constructor --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — same_method_other_receiver_inline_constructor (2)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless same_method_other_receiver_inline_constructor --reason "..."`

Updated:
- `expected/human.txt`

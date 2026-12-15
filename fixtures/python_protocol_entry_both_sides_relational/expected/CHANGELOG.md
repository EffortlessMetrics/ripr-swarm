# Golden Output Changes

## Pending — python_protocol_entry_both_sides_relational (1)

Reason:
RIPR-SPEC-0238: a builtin protocol entry on the owner class on both sides relates the dunder to itself (#17849)

Command:
`cargo xtask goldens bless python_protocol_entry_both_sides_relational --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_both_sides_relational (2)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_protocol_entry_both_sides_relational --reason "..."`

Updated:
- `expected/human.txt`

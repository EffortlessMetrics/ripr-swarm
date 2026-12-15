# Golden Output Changes

## Pending — rust_operand_literal_early_return (1)

Reason:
RIPR-SPEC-0094 #18046: an operand literal of a changed arithmetic value (100 in 100 - .. * 90 / len) no longer confirms observation, so the early-return-only pin leaves the tail weakly_exposed

Command:
`cargo xtask goldens bless rust_operand_literal_early_return --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_operand_literal_early_return (2)

Reason:
RIPR-SPEC-0094: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_operand_literal_early_return --reason "..."`

Updated:
- `expected/human.txt`

# Golden Output Changes

## Pending — direct_collection_lent_local (1)

Reason:
RIPR-SPEC-0094: #18861 control, the lent collection keeps its credit

Command:
`cargo xtask goldens bless direct_collection_lent_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — direct_collection_lent_local (2)

Reason:
RIPR-SPEC-0094: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless direct_collection_lent_local --reason "..."`

Updated:
- `expected/human.txt`

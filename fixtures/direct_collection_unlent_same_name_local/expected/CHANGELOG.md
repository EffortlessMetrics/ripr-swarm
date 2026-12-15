# Golden Output Changes

## Pending — direct_collection_unlent_same_name_local (1)

Reason:
RIPR-SPEC-0094: #18861 a same-named local the test never lends is not the owner's collection

Command:
`cargo xtask goldens bless direct_collection_unlent_same_name_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — direct_collection_unlent_same_name_local (2)

Reason:
RIPR-SPEC-0094: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless direct_collection_unlent_same_name_local --reason "..."`

Updated:
- `expected/human.txt`

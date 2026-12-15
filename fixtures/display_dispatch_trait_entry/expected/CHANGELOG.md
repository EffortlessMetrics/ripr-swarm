# Golden Output Changes

## Pending — display_dispatch_trait_entry (1)

Reason:
RIPR-SPEC-0108: new #18589 trait method entry fixture

Command:
`cargo xtask goldens bless display_dispatch_trait_entry --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — display_dispatch_trait_entry (2)

Reason:
RIPR-SPEC-0108: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless display_dispatch_trait_entry --reason "..."`

Updated:
- `expected/human.txt`

# Golden Output Changes

## Pending — python_init_default_return_arrow_no_boundary (1)

Reason:
RIPR-SPEC-0028: new fixture for #17857 signature default has no boundary discriminator

Command:
`cargo xtask goldens bless python_init_default_return_arrow_no_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_init_default_return_arrow_no_boundary (2)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_init_default_return_arrow_no_boundary --reason "..."`

Updated:
- `expected/human.txt`

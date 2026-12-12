# Golden Output Changes

## Pending — collection_argument_plain_rebound (1)

Reason:
RIPR-SPEC-0094: an assertion on a replacement vector does not observe the changed push.

Command:
`cargo xtask goldens bless collection_argument_plain_rebound --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — collection_argument_plain_rebound (2)

Reason:
RIPR-SPEC-0094: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless collection_argument_plain_rebound --reason "..."`

Updated:
- `expected/human.txt`

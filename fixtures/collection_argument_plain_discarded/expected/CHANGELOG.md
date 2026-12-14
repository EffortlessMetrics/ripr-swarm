# Golden Output Changes

## Pending — collection_argument_plain_discarded (1)

Reason:
RIPR-SPEC-0094 / #18524: an assertion on a vector the test emptied and refilled does not observe the changed push.

Command:
`cargo xtask goldens bless collection_argument_plain_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — collection_argument_plain_discarded (2)

Reason:
RIPR-SPEC-0094: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless collection_argument_plain_discarded --reason "..."`

Updated:
- `expected/human.txt`

# Golden Output Changes

## Pending — typescript_call_argument_field_stubbed_fetch (1)

Reason:
RIPR-SPEC-0098: #17554 a field passed to an unbound global call is not observed by the owner's return

Command:
`cargo xtask goldens bless typescript_call_argument_field_stubbed_fetch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_call_argument_field_stubbed_fetch (2)

Reason:
RIPR-SPEC-0098: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_call_argument_field_stubbed_fetch --reason "..."`

Updated:
- `expected/human.txt`

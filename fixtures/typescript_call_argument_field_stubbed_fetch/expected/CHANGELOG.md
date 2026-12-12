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
RIPR-SPEC-0088: #17796 a TypeScript preview gap id is named on human, GitHub and SARIF as in check JSON

Command:
`cargo xtask goldens bless typescript_call_argument_field_stubbed_fetch --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

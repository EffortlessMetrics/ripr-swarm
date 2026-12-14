# Golden Output Changes

## Pending — typescript_call_argument_field_workspace_callee (1)

Reason:
RIPR-SPEC-0098: #17554 a field passed to a callee the file declares keeps the return reading

Command:
`cargo xtask goldens bless typescript_call_argument_field_workspace_callee --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_call_argument_field_workspace_callee (2)

Reason:
RIPR-SPEC-0098: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_call_argument_field_workspace_callee --reason "..."`

Updated:
- `expected/human.txt`

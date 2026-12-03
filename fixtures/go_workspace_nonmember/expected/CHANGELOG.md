# Golden Output Changes

## Pending — go_workspace_nonmember (1)

Reason:
Pin current unsupported Go scope for the changed input in the owned fixture (RIPR-SPEC-0414, #6370).

Command:
`cargo xtask goldens bless go_workspace_nonmember --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

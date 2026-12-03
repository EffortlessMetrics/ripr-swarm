# Golden Output Changes

## Pending — go_build_context (1)

Reason:
Pin current unsupported Go scope for the changed input in the owned fixture (RIPR-SPEC-0414, #6370).

Command:
`cargo xtask goldens bless go_build_context --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

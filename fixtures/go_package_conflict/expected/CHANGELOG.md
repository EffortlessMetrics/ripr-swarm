# Golden Output Changes

## Pending — go_package_conflict (1)

Reason:
Pin current unsupported Go scope for the changed input in the owned fixture (RIPR-SPEC-0414, #6370).

Command:
`cargo xtask goldens bless go_package_conflict --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

# Golden Output Changes

## Pending — go_redirected_import (1)

Reason:
Pin current unsupported Go scope for the changed input in the owned fixture (RIPR-SPEC-0414, #6370).

Command:
`cargo xtask goldens bless go_redirected_import --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

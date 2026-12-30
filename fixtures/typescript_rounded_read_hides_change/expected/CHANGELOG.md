# Golden Output Changes

## Pending — typescript_rounded_read_hides_change (1)

Reason:
RIPR-SPEC-0243: #20317 a read that hides the changed result earns no exact credit

Command:
`cargo xtask goldens bless typescript_rounded_read_hides_change --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

# Golden Output Changes

## Pending — typescript_early_exit_taken_before_change (1)

Reason:
RIPR-SPEC-0243: #17978 early exit before the changed line

Command:
`cargo xtask goldens bless typescript_early_exit_taken_before_change --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_early_exit_taken_before_change (2)

Reason:
RIPR-SPEC-0246: unentered guard, early-exit and catch-arm notes use static wording instead of claiming the line never runs (#17342)

Command:
`cargo xtask goldens bless typescript_early_exit_taken_before_change --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

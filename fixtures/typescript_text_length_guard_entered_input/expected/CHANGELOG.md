# Golden Output Changes

## Pending — typescript_text_length_guard_entered_input (1)

Reason:
RIPR-SPEC-0243: #17978 length and null guards read from literal arguments

Command:
`cargo xtask goldens bless typescript_text_length_guard_entered_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_text_length_guard_entered_input (2)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_text_length_guard_entered_input --reason "..."`

Updated:
- `expected/human.txt`

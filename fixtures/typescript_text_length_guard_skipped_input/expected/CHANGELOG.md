# Golden Output Changes

## Pending — typescript_text_length_guard_skipped_input (1)

Reason:
RIPR-SPEC-0243: #17978 length and null guards read from literal arguments

Command:
`cargo xtask goldens bless typescript_text_length_guard_skipped_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_text_length_guard_skipped_input (2)

Reason:
RIPR-SPEC-0246: unentered guard, early-exit and catch-arm notes use static wording instead of claiming the line never runs (#17342)

Command:
`cargo xtask goldens bless typescript_text_length_guard_skipped_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

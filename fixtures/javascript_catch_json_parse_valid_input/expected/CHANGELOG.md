# Golden Output Changes

## Pending — javascript_catch_json_parse_valid_input (1)

Reason:
RIPR-SPEC-0246 and RIPR-SPEC-0108: a catch arm guarding JSON.parse of valid JSON literals is unreached, with an invalid-input control (#17777)

Command:
`cargo xtask goldens bless javascript_catch_json_parse_valid_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_catch_json_parse_valid_input (2)

Reason:
RIPR-SPEC-0246: unentered guard, early-exit and catch-arm notes use static wording instead of claiming the line never runs (#17342)

Command:
`cargo xtask goldens bless javascript_catch_json_parse_valid_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

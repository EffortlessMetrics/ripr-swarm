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
RIPR-SPEC-0082: preview note wording (#17751)

Command:
`cargo xtask goldens bless javascript_catch_json_parse_valid_input --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_catch_json_parse_valid_input (3)

Reason:
RIPR-SPEC-0002: #17731 item 5, the withheld repair-start reason names JavaScript for a JavaScript finding (human text only)

Command:
`cargo xtask goldens bless javascript_catch_json_parse_valid_input --reason "..."`

Updated:
- `expected/human.txt`

# Golden Output Changes

## Pending — javascript_catch_json_parse_invalid_input_exposed (1)

Reason:
RIPR-SPEC-0246 and RIPR-SPEC-0108: a catch arm guarding JSON.parse of valid JSON literals is unreached, with an invalid-input control (#17777)

Command:
`cargo xtask goldens bless javascript_catch_json_parse_invalid_input_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_catch_json_parse_invalid_input_exposed (2)

Reason:
RIPR-SPEC-0108: explain related test matches when ripr cannot name a test that would notice the change (#17440 item 6)

Command:
`cargo xtask goldens bless javascript_catch_json_parse_invalid_input_exposed --reason "..."`

Updated:
- `expected/human.txt`

## Pending — javascript_catch_json_parse_invalid_input_exposed (3)

Reason:
RIPR-SPEC-0122: name the selected preview verdict on the State line and retain its advisory scope (#17440).

Command:
`cargo xtask goldens bless javascript_catch_json_parse_invalid_input_exposed --reason "..."`

Updated:
- `expected/human.txt`

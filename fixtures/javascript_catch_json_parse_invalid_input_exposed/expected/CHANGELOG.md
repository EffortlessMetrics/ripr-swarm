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
RIPR-SPEC-0246: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless javascript_catch_json_parse_invalid_input_exposed --reason "..."`

Updated:
- `expected/human.txt`

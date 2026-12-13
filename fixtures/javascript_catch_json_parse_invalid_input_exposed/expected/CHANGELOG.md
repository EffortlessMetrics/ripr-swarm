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
RIPR-SPEC-0224: exposed finding with abstaining headline no longer says no discriminating test identified (#17145)

Command:
`cargo xtask goldens bless javascript_catch_json_parse_invalid_input_exposed --reason "..."`

Updated:
- `expected/human.txt`

## Pending — javascript_catch_json_parse_invalid_input_exposed (3)

Reason:
RIPR-SPEC-0122: formatting-only re-bless; the no-related-test headline says it in plain words (#12907)

Command:
`cargo xtask goldens bless javascript_catch_json_parse_invalid_input_exposed --reason "..."`

Updated:
- `expected/human.txt`

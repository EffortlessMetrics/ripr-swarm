# Golden Output Changes

## Pending — javascript_catch_json_parse_invalid_input_exposed

Reason:
RIPR-SPEC-0243 #17346. Describe observed `assert.*` checks without inferring a test runner.

Command:
`ripr check --root fixtures/javascript_catch_json_parse_invalid_input_exposed/input --diff fixtures/javascript_catch_json_parse_invalid_input_exposed/diff.patch --mode fast` with the affected output formats.

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — javascript_catch_json_parse_invalid_input_exposed (1)

Reason:
RIPR-SPEC-0246 and RIPR-SPEC-0108: a catch arm guarding JSON.parse of valid JSON literals is unreached, with an invalid-input control (#17777)

Command:
`cargo xtask goldens bless javascript_catch_json_parse_invalid_input_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

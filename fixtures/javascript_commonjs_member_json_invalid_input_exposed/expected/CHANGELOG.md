# Golden Output Changes

## Pending — javascript_commonjs_member_json_invalid_input_exposed (1)

Reason:
RIPR-SPEC-0243: a member require binding keeps credit when invalid JSON reaches the catch arm, #17972

Command:
`cargo xtask goldens bless javascript_commonjs_member_json_invalid_input_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_commonjs_member_json_invalid_input_exposed (2)

Reason:
RIPR-SPEC-0243 #17346. Describe observed `assert.*` checks without inferring a test runner.

Command:
`cargo xtask goldens bless javascript_commonjs_member_json_invalid_input_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

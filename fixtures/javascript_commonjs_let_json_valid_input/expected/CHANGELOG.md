# Golden Output Changes

## Pending — javascript_commonjs_let_json_valid_input (1)

Reason:
RIPR-SPEC-0243: let-bound CommonJS tests receive the JSON.parse catch-arm reading of their const twins, #17972

Command:
`cargo xtask goldens bless javascript_commonjs_let_json_valid_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_commonjs_let_json_valid_input (2)

Reason:
RIPR-SPEC-0243: no repair packet from a call that cannot show the change (#20858)

Command:
`cargo xtask goldens bless javascript_commonjs_let_json_valid_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

# Golden output change: javascript_catch_json_parse_valid_input

Reason:
RIPR-SPEC-0243: no repair packet and no target shape when the tested inputs give both versions the same result (#20858)

Command:
`cargo xtask goldens bless javascript_catch_json_parse_valid_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

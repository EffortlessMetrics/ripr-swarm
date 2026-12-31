# Golden output change: typescript_throw_limit_rest_plain_code

Reason:
RIPR-SPEC-0097: #23391, code after a changed limit that cannot throw keeps a bare check

Command:
`cargo xtask goldens bless typescript_throw_limit_rest_plain_code --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

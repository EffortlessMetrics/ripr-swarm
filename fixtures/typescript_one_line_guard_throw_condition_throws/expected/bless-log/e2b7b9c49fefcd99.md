# Golden output change: typescript_one_line_guard_throw_condition_throws

Reason:
RIPR-SPEC-0027: #20478 one-line guard whose condition throws first must not read exposed

Command:
`cargo xtask goldens bless typescript_one_line_guard_throw_condition_throws --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

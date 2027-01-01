# Golden Output Changes

## Pending — javascript_one_line_export_throw_message (1)

Reason:
RIPR-SPEC-0243 rule 4: skip the changed throw on one-line exported owners by file line (#19522)

Command:
`cargo xtask goldens bless javascript_one_line_export_throw_message --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
## Pending — javascript_one_line_export_throw_message (2)

Reason:
RIPR-SPEC-0243: fixture sources use .js for file-policy retention

Command:
`cargo xtask goldens bless javascript_one_line_export_throw_message --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_one_line_export_throw_message (3)

Reason:
RIPR-SPEC-0243 #17346. Describe observed `assert.*` checks without inferring a test runner.

Command:
`cargo xtask goldens bless javascript_one_line_export_throw_message --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

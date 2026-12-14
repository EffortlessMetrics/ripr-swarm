# Golden Output Changes

## Pending — javascript_commonjs_entered_branch

Reason:
RIPR-SPEC-0243 #17346. Describe observed `assert.*` checks without inferring a test runner.

Command:
`ripr check --root fixtures/javascript_commonjs_entered_branch/input --diff fixtures/javascript_commonjs_entered_branch/diff.patch --mode fast` with the affected output formats.

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — javascript_commonjs_entered_branch (1)

Reason:
RIPR-SPEC-0243: #17977 CommonJS require bindings and export statements read like their ES-module spellings in the untaken-branch reader

Command:
`cargo xtask goldens bless javascript_commonjs_entered_branch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

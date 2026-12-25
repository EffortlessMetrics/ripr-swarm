# Golden Output Changes

## Pending — javascript_commonjs_entered_branch (1)

Reason:
RIPR-SPEC-0243: #17977 CommonJS require bindings and export statements read like their ES-module spellings in the untaken-branch reader

Command:
`cargo xtask goldens bless javascript_commonjs_entered_branch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_commonjs_entered_branch (2)

Reason:
RIPR-SPEC-0087: a proved CommonJS binding no longer reads unresolved, a refused one names its require, and a change no related call runs offers no packet (#20501)

Command:
`cargo xtask goldens bless javascript_commonjs_entered_branch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

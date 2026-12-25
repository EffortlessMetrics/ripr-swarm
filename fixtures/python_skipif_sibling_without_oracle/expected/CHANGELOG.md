# Golden Output Changes

## Pending — python_skipif_sibling_without_oracle (1)

Reason:
RIPR-SPEC-0238: #17646 a skipif test that lends no oracle does not raise the activation limit; a direct one does

Command:
`cargo xtask goldens bless python_skipif_sibling_without_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

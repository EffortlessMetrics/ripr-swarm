# Golden Output Changes

## Pending — python_raise_line_argument_call_no_credit (1)

Reason:
RIPR-SPEC-0238: a changed raise line past an argument call that raises first reads weakly_exposed (#19721)

Command:
`cargo xtask goldens bless python_raise_line_argument_call_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

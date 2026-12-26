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

## Pending — python_raise_line_argument_call_no_credit (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_raise_line_argument_call_no_credit (3)

Reason:
RIPR-SPEC-0224: a test that asserts only another behavior shows that assertion ungraded, with a matching confidence cap and repair wording (#20254)

Command:
`cargo xtask goldens bless python_raise_line_argument_call_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

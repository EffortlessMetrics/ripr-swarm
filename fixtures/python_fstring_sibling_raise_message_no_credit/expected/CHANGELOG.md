# Golden Output Changes

## Pending — python_fstring_sibling_raise_message_no_credit (1)

Reason:
RIPR-SPEC-0108: an f-string raise-message edit under a non-discriminating match= pattern stays weakly_exposed (#17760)

Command:
`cargo xtask goldens bless python_fstring_sibling_raise_message_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_fstring_sibling_raise_message_no_credit (2)

Reason:
RIPR-SPEC-0028: #17436 error-path repair targets the test that expects the error

Command:
`cargo xtask goldens bless python_fstring_sibling_raise_message_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_fstring_sibling_raise_message_no_credit (3)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_fstring_sibling_raise_message_no_credit (4)

Reason:
RIPR-SPEC-0224: a test that asserts only another behavior shows that assertion ungraded, with a matching confidence cap and repair wording (#20254)

Command:
`cargo xtask goldens bless python_fstring_sibling_raise_message_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

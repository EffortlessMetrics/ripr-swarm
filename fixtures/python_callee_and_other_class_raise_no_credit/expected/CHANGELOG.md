# Golden Output Changes

## Pending — python_callee_and_other_class_raise_no_credit (1)

Reason:
RIPR-SPEC-0108: a raise-message edit under a callee-raise match= pattern or an other-class assertion stays weakly_exposed (#17580)

Command:
`cargo xtask goldens bless python_callee_and_other_class_raise_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_callee_and_other_class_raise_no_credit (2)

Reason:
RIPR-SPEC-0238: a pattern that matches neither message is read as pinning a different raise, also without a sibling raise in the owner (#17580)

Command:
`cargo xtask goldens bless python_callee_and_other_class_raise_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_callee_and_other_class_raise_no_credit (3)

Reason:
RIPR-SPEC-0122: the Python verify confidence is printed on its own line, outside the Bash command (#17363)

Command:
`cargo xtask goldens bless python_callee_and_other_class_raise_no_credit --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_callee_and_other_class_raise_no_credit (4)

Reason:
RIPR-SPEC-0224: a test that asserts only another behavior shows that assertion ungraded, with a matching confidence cap and repair wording (#20254)

Command:
`cargo xtask goldens bless python_callee_and_other_class_raise_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

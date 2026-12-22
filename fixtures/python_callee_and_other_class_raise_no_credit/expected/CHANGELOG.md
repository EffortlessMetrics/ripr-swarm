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

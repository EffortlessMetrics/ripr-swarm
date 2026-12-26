# Golden Output Changes

## Pending — python_condition_same_truth_raises_weakly_exposed (1)

Reason:
RIPR-SPEC-0238: #20393 new fixture, a raises pin on an earlier raise does not credit a condition every strong call reads the same

Command:
`cargo xtask goldens bless python_condition_same_truth_raises_weakly_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_condition_same_truth_raises_weakly_exposed (2)

Reason:
RIPR-SPEC-0238: every related call counts (#20393)

Command:
`cargo xtask goldens bless python_condition_same_truth_raises_weakly_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

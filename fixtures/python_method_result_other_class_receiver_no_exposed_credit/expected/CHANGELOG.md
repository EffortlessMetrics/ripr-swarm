# Golden Output Changes

## Pending — python_method_result_other_class_receiver_no_exposed_credit (2)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_method_result_other_class_receiver_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_method_result_other_class_receiver_no_exposed_credit (1)

Reason:
RIPR-SPEC-0238: #17883 an exact equality on a method owner's result through a bound receiver observes the owner's output

Command:
`cargo xtask goldens bless python_method_result_other_class_receiver_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_result_other_class_receiver_no_exposed_credit (2)

Reason:
RIPR-SPEC-0238: a method repair target needs a receiver bound to the owner's class (#11058); also refreshes the output to main's current render

Command:
`cargo xtask goldens bless python_method_result_other_class_receiver_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

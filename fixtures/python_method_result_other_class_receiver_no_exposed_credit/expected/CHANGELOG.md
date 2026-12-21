# Golden Output Changes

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
RIPR-SPEC-0238: repair placement only on a receiver bound to the owner class (#19942); Draft receiver loses placement, class unchanged

Command:
`cargo xtask goldens bless python_method_result_other_class_receiver_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

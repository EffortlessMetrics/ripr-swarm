# Golden Output Changes

## Pending — python_method_result_set_wrapper_reorder_no_exposed_credit (2)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_method_result_set_wrapper_reorder_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_method_result_set_wrapper_reorder_no_exposed_credit (1)

Reason:
RIPR-SPEC-0238: #18849 owner-result credit refuses order-erasing wrappers and changed side-effect writes

Command:
`cargo xtask goldens bless python_method_result_set_wrapper_reorder_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

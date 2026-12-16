# Golden Output Changes

## Pending — python_method_result_side_effect_only_no_exposed_credit (1)

Reason:
RIPR-SPEC-0238: #18849 owner-result credit refuses order-erasing wrappers and changed side-effect writes

Command:
`cargo xtask goldens bless python_method_result_side_effect_only_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_result_side_effect_only_no_exposed_credit (2)

Reason:
RIPR-SPEC-0238: side-effect control moved to an alternate-constructor receiver after #17650 (#18849)

Command:
`cargo xtask goldens bless python_method_result_side_effect_only_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

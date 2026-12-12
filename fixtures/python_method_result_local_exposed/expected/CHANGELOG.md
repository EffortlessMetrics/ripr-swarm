# Golden Output Changes

## Pending — python_method_result_local_exposed (1)

Reason:
RIPR-SPEC-0238: #17883 an exact equality on a method owner's result through a bound receiver observes the owner's output

Command:
`cargo xtask goldens bless python_method_result_local_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_result_local_exposed (2)

Reason:
RIPR-SPEC-0238: #18849 owner-result credit refuses order-erasing wrappers and changed side-effect writes

Command:
`cargo xtask goldens bless python_method_result_local_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

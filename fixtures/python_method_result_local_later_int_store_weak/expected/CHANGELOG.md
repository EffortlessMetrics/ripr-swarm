# Golden Output Changes

## Pending — python_method_result_local_later_int_store_weak (2)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_method_result_local_later_int_store_weak --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_method_result_local_later_int_store_weak (1)

Reason:
RIPR-SPEC-0238: #19801 result-local key replaced by a later write

Command:
`cargo xtask goldens bless python_method_result_local_later_int_store_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_result_local_later_int_store_weak (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

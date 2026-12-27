# Golden Output Changes

## Pending — python_method_result_local_rebound_value_weak (3)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_method_result_local_rebound_value_weak --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_method_result_local_rebound_value_weak (1)

Reason:
RIPR-SPEC-0238: #18742 result-local over-credit control

Command:
`cargo xtask goldens bless python_method_result_local_rebound_value_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_result_local_rebound_value_weak (2)

Reason:
RIPR-SPEC-0238: an overwritten changed value is named instead of asking for another output assertion (#19856 review)

Command:
`cargo xtask goldens bless python_method_result_local_rebound_value_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_result_local_rebound_value_weak (3)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

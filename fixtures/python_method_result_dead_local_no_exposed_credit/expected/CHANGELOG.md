# Golden Output Changes

## Pending — python_method_result_dead_local_no_exposed_credit (2)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_method_result_dead_local_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_method_result_dead_local_no_exposed_credit (1)

Reason:
RIPR-SPEC-0238: #18849 owner-result credit needs a changed predicate whose arms decide the returned value

Command:
`cargo xtask goldens bless python_method_result_dead_local_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_result_dead_local_no_exposed_credit (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

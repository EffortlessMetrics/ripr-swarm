# Golden Output Changes

## Pending — python_method_result_local_read_alias_changed_weak (2)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_method_result_local_read_alias_changed_weak --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_method_result_local_read_alias_changed_weak (1)

Reason:
RIPR-SPEC-0238: #18742 result-local read-then-change control

Command:
`cargo xtask goldens bless python_method_result_local_read_alias_changed_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_result_local_read_alias_changed_weak (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

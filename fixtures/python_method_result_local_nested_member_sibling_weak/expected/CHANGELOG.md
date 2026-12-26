# Golden Output Changes

## Pending — python_method_result_local_nested_member_sibling_weak (1)

Reason:
RIPR-SPEC-0238: a read below a changed result key must name a re-valued member (#19685)

Command:
`cargo xtask goldens bless python_method_result_local_nested_member_sibling_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_result_local_nested_member_sibling_weak (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

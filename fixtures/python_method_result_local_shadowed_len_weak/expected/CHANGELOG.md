# Golden Output Changes

## Pending — python_method_result_local_shadowed_len_weak (1)

Reason:
RIPR-SPEC-0238: result-local shadowed builtin and alias stay weak (#18706)

Command:
`cargo xtask goldens bless python_method_result_local_shadowed_len_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_result_local_shadowed_len_weak (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363; fixture arrived on main after the candidate transformation

Command:
`cargo xtask goldens bless python_method_result_local_shadowed_len_weak --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

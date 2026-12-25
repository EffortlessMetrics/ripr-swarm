# Golden Output Changes

## Pending — python_method_result_local_builtin_len_exposed (1)

Reason:
RIPR-SPEC-0238: result-local shadowed builtin and alias stay weak (#18706)

Command:
`cargo xtask goldens bless python_method_result_local_builtin_len_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

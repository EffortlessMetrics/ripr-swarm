# Golden Output Changes

## Pending — python_ternary_global_target_module_named_local (2)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_ternary_global_target_module_named_local --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_ternary_global_target_module_named_local (1)

Reason:
RIPR-SPEC-0238: a test local reusing the module name does not read the declared global (#17644)

Command:
`cargo xtask goldens bless python_ternary_global_target_module_named_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_ternary_global_target_module_named_local (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

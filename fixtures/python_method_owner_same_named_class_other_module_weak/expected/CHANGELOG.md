# Golden Output Changes

## Pending — python_method_owner_same_named_class_other_module_weak (1)

Reason:
RIPR-SPEC-0028: a same-named class from another workspace module is not the owner's class; the package re-export is (#15967)

Command:
`cargo xtask goldens bless python_method_owner_same_named_class_other_module_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_owner_same_named_class_other_module_weak (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

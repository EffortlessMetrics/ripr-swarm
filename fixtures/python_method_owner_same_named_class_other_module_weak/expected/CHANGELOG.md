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
RIPR-SPEC-0028: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_method_owner_same_named_class_other_module_weak --reason "..."`

Updated:
- `expected/human.txt`

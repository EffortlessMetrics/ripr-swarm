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
RIPR-SPEC-0238: a method repair target needs a receiver bound to the owner's class (#11058); also refreshes the output to main's current render

Command:
`cargo xtask goldens bless python_method_owner_same_named_class_other_module_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_owner_same_named_class_other_module_weak (3)

Reason:
RIPR-SPEC-0028: the next step names the changed method when no related test is bound to its class (#19943)

Command:
`cargo xtask goldens bless python_method_owner_same_named_class_other_module_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_owner_same_named_class_other_module_weak (4)

Reason:
RIPR-SPEC-0238: neutral next-step wording when the related call cannot be tied to the class (#19943)

Command:
`cargo xtask goldens bless python_method_owner_same_named_class_other_module_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

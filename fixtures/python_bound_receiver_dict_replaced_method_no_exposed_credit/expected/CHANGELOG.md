# Golden Output Changes

## Pending — python_bound_receiver_dict_replaced_method_no_exposed_credit (1)

Reason:
RIPR-SPEC-0238: a method replaced through the instance dict withholds bound-receiver credit (#19495)

Command:
`cargo xtask goldens bless python_bound_receiver_dict_replaced_method_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_bound_receiver_dict_replaced_method_no_exposed_credit (2)

Reason:
RIPR-SPEC-0238: the only related test replaces the method on its receiver, so the finding has no runnable repair target (#11058)

Command:
`cargo xtask goldens bless python_bound_receiver_dict_replaced_method_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

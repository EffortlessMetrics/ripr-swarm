# Golden Output Changes

## Pending — python_local_receiver_other_class_instance_weak (1)

Reason:
RIPR-SPEC-0238: a local bound once to the owner class stays a receiver when the class is constructed again (#17495)

Command:
`cargo xtask goldens bless python_local_receiver_other_class_instance_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_local_receiver_other_class_instance_weak (2)

Reason:
RIPR-SPEC-0238: a Python finding a base would not start says it has no startable repair packet instead of pointing at --base (#17401, #17605 review)

Command:
`cargo xtask goldens bless python_local_receiver_other_class_instance_weak --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_local_receiver_other_class_instance_weak (3)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

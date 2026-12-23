# Golden Output Changes

## Pending — python_local_receiver_other_class_instance_weak (2)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_local_receiver_other_class_instance_weak --reason "..."`

Updated:
- `expected/human.txt`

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
RIPR-SPEC-0238: a syntactic method call on a receiver not bound to the changed owner's class keeps its relation row but no longer yields a repair card (#18549)

Command:
`cargo xtask goldens bless python_local_receiver_other_class_instance_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

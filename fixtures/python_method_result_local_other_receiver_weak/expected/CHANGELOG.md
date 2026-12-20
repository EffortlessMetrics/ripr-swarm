# Golden Output Changes

## Pending — python_method_result_local_other_receiver_weak (1)

Reason:
RIPR-SPEC-0238: a local holding the method result on a bound receiver is the method's output (#17650)

Command:
`cargo xtask goldens bless python_method_result_local_other_receiver_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_result_local_other_receiver_weak (2)

Reason:
RIPR-SPEC-0238: a Python finding a base would not start says it has no startable repair packet (#17401)

Command:
`cargo xtask goldens bless python_method_result_local_other_receiver_weak --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_method_result_local_other_receiver_weak (3)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

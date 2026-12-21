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
RIPR-SPEC-0238: repair placement only on a receiver bound to the owner class (#19942); Other receiver loses placement, class unchanged

Command:
`cargo xtask goldens bless python_method_result_local_other_receiver_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

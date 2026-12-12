# Golden Output Changes

## Pending — python_receiver_tuple_value_keeps_binding (1)

Reason:
RIPR-SPEC-0238 / #17878: new fixture; native Python old/new runs establish the class (a receiver rebound by a tuple target is not bound once; a tuple value is not a binding)

Command:
`cargo xtask goldens bless python_receiver_tuple_value_keeps_binding --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_receiver_tuple_value_keeps_binding (2)

Reason:
RIPR-SPEC-0108 / #17878: add the full human classification projection the honesty corpus reads; class and JSON unchanged

Command:
`cargo xtask goldens bless python_receiver_tuple_value_keeps_binding --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_receiver_tuple_value_keeps_binding (3)

Reason:
RIPR-SPEC-0238: #17878 weak case and control now share one assertion

Command:
`cargo xtask goldens bless python_receiver_tuple_value_keeps_binding --reason "..."`

Updated:
- `expected/check.json`

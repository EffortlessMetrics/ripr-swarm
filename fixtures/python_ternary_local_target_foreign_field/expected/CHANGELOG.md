# Golden Output Changes

## Pending — python_ternary_local_target_foreign_field (1)

Reason:
RIPR-SPEC-0238: a method local's name is not a changed sink (#17644)

Command:
`cargo xtask goldens bless python_ternary_local_target_foreign_field --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_ternary_local_target_foreign_field (2)

Reason:
RIPR-SPEC-0238: a Python finding a base would not start says it has no startable repair packet instead of pointing at --base (#17401)

Command:
`cargo xtask goldens bless python_ternary_local_target_foreign_field --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_ternary_local_target_foreign_field (3)

Reason:
RIPR-SPEC-0238: repair placement only on a receiver bound to the owner class (#19942); unrelated client loses placement, class unchanged

Command:
`cargo xtask goldens bless python_ternary_local_target_foreign_field --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

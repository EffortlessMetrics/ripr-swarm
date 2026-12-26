# Golden Output Changes

## Pending — python_nested_callback_caller_reach_names_limitation (1)

Reason:
RIPR-SPEC-0201: #17437 a nested callback whose enclosing function tests reach through a caller names the enclosing-factory reach limitation

Command:
`cargo xtask goldens bless python_nested_callback_caller_reach_names_limitation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_nested_callback_caller_reach_names_limitation (2)

Reason:
RIPR-SPEC-0201: #17437 full human output for the nested callback fixture

Command:
`cargo xtask goldens bless python_nested_callback_caller_reach_names_limitation --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_nested_callback_caller_reach_names_limitation (3)

Reason:
RIPR-SPEC-0201: #17437 review repair, next step and unresolved edge wording

Command:
`cargo xtask goldens bless python_nested_callback_caller_reach_names_limitation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_nested_callback_caller_reach_names_limitation (4)

Reason:
RIPR-SPEC-0088: a reach-family static limitation's Next replaces the generic transitive_reach_unresolved Next (#18905)

Command:
`cargo xtask goldens bless python_nested_callback_caller_reach_names_limitation --reason "..."`

Updated:
- `expected/human-full.txt`

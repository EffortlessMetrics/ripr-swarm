# Golden Output Changes

## Pending — rival_method_path_call_other_type (1)

Reason:
RIPR-SPEC-0114: #18010 a path call whose declared return type is another type does not bind the receiver to the path type

Command:
`cargo xtask goldens bless rival_method_path_call_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rival_method_path_call_other_type (2)

Reason:
RIPR-SPEC-0114: #18010 add the full human surface the honesty corpus reads

Command:
`cargo xtask goldens bless rival_method_path_call_other_type --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rival_method_path_call_other_type (3)

Reason:
RIPR-SPEC-0114: #18010 drop the trailing blank context line from the fixture diff (input identity only)

Command:
`cargo xtask goldens bless rival_method_path_call_other_type --reason "..."`

Updated:
- `expected/check.json`

## Pending — rival_method_path_call_other_type (4)

Reason:
RIPR-SPEC-0114: #18010 helper-chain stop suffix re-blessed on main's public-API next-step wording (#17789)

Command:
`cargo xtask goldens bless rival_method_path_call_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

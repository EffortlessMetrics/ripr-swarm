# Golden Output Changes

## Pending — python_staticmethod_type_self_alias_names_limitation (1)

Reason:
RIPR-SPEC-0201: same-class reach follows a local bound to the receiver's class (#17472)

Command:
`cargo xtask goldens bless python_staticmethod_type_self_alias_names_limitation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_staticmethod_type_self_alias_names_limitation (2)

Reason:
RIPR-SPEC-0238: refresh #17472 alias fixtures for the #17598 no-path wording

Command:
`cargo xtask goldens bless python_staticmethod_type_self_alias_names_limitation --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_staticmethod_type_self_alias_names_limitation (3)

Reason:
RIPR-SPEC-0028: #18927 widens the python_transitive_reach_unresolved limitation text to name a longer chain of callers; fixture came from #18661 with the earlier wording

Command:
`cargo xtask goldens bless python_staticmethod_type_self_alias_names_limitation --reason "..."`

Updated:
- `expected/human-full.txt`

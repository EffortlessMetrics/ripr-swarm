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

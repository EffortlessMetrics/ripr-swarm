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
RIPR-SPEC-0201: slice-2 same-class caller relation lists the test that calls bump_prerelease as a weak reach-only helper_owner_call row for the cls = type(self) alias edge (#17472, #18345); no oracle credit

Command:
`cargo xtask goldens bless python_staticmethod_type_self_alias_names_limitation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_staticmethod_type_self_alias_names_limitation (4)

Reason:
RIPR-SPEC-0122: Summary wording 'N only through a test link ripr could not confirm, so no test is known to notice it' (PR 18377) applied to newer fixture

Command:
`cargo xtask goldens bless python_staticmethod_type_self_alias_names_limitation --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_staticmethod_type_self_alias_names_limitation (5)

Reason:
RIPR-SPEC-0201: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_staticmethod_type_self_alias_names_limitation --reason "..."`

Updated:
- `expected/human.txt`

# Golden Output Changes

## Pending — python_built_object_unrelated_member (1)

Reason:
RIPR-SPEC-0238: One `weakly_exposed` finding: every assertion reads the built object through a member that cannot read the changed argument.

Command:
`cargo xtask goldens bless python_built_object_unrelated_member --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

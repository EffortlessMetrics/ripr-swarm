# Golden Output Changes

## Pending — python_imported_builtin_alias_raise_match (1)

Reason:
RIPR-SPEC-0238: new negative fixture; an imported alias of the old builtin under an exact match= context stays weakly_exposed (#15356)

Command:
`cargo xtask goldens bless python_imported_builtin_alias_raise_match --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

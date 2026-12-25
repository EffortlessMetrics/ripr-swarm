# Golden Output Changes

## Pending — python_returned_dict_local_sibling_key (2)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_returned_dict_local_sibling_key --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_returned_dict_local_sibling_key (1)

Reason:
RIPR-SPEC-0028: new fixture for a changed local feeding one returned dict key (#18851)

Command:
`cargo xtask goldens bless python_returned_dict_local_sibling_key --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_returned_dict_local_sibling_key (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

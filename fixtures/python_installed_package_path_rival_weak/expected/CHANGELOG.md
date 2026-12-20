# Golden Output Changes

## Pending — python_installed_package_path_rival_weak (1)

Reason:
RIPR-SPEC-0028: #17879 installed package name and a same-named file under another directory

Command:
`cargo xtask goldens bless python_installed_package_path_rival_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_installed_package_path_rival_weak (2)

Reason:
RIPR-SPEC-0028: #17879 installed package name and a same-named file under another directory

Command:
`cargo xtask goldens bless python_installed_package_path_rival_weak --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_installed_package_path_rival_weak (3)

Reason:
RIPR-SPEC-0238: #18229 next step for a boundary case the related test already places (the test calls limit(11) on the rival copy)

Command:
`cargo xtask goldens bless python_installed_package_path_rival_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_installed_package_path_rival_weak (4)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

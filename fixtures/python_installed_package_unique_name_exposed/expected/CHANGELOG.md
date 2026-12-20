# Golden Output Changes

## Pending — python_installed_package_unique_name_exposed (1)

Reason:
RIPR-SPEC-0028: #17879 installed package name and a same-named file under another directory

Command:
`cargo xtask goldens bless python_installed_package_unique_name_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_installed_package_unique_name_exposed (2)

Reason:
RIPR-SPEC-0028: #17879 installed package name and a same-named file under another directory

Command:
`cargo xtask goldens bless python_installed_package_unique_name_exposed --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_installed_package_unique_name_exposed (3)

Reason:
RIPR-SPEC-0238: #19330 (#17225) no longer singles out the observing test for an installed-package-name import; verdict stays exposed (observer gap noted on #19330)

Command:
`cargo xtask goldens bless python_installed_package_unique_name_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

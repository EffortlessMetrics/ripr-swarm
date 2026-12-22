# Golden Output Changes

## Pending — python_constructor_raise_shadowed_dataclass_no_credit (1)

Reason:
RIPR-SPEC-0028: a __post_init__ that does not run on construction gets no raise credit (#19746)

Command:
`cargo xtask goldens bless python_constructor_raise_shadowed_dataclass_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_constructor_raise_shadowed_dataclass_no_credit (2)

Reason:
RIPR-SPEC-0238: no repair card when the module's own decorator builds the class (#19942)

Command:
`cargo xtask goldens bless python_constructor_raise_shadowed_dataclass_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_constructor_raise_shadowed_dataclass_no_credit (3)

Reason:
RIPR-SPEC-0238: the replaced-method next step names the string and workspace-call routes (#19942)

Command:
`cargo xtask goldens bless python_constructor_raise_shadowed_dataclass_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

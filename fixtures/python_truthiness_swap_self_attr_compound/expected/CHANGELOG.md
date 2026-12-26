# Golden Output Changes

## Pending — python_truthiness_swap_self_attr_compound (1)

Reason:
Pin the missing zero port in a compound truthiness change under RIPR-SPEC-0028 (#11890).

Command:
`ripr check --root fixtures/python_truthiness_swap_self_attr_compound/input --diff fixtures/python_truthiness_swap_self_attr_compound/diff.patch --mode fast` with `--json`, `--legend` and `--format human-full`, using the fixture output projections.

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_truthiness_swap_self_attr_compound (2)

Reason:
RIPR-SPEC-0028: refresh this PR's fixture on current main.

Command:
`cargo xtask goldens bless python_truthiness_swap_self_attr_compound --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

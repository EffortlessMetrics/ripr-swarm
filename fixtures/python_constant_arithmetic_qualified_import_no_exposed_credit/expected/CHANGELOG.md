# Golden Output Changes

## Pending — python_constant_arithmetic_qualified_import_no_exposed_credit (1)

Reason:
RIPR-SPEC-0028: #16973 a qualified owner call no related input separates reads weakly exposed

Command:
`cargo xtask goldens bless python_constant_arithmetic_qualified_import_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_constant_arithmetic_qualified_import_no_exposed_credit (2)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_constant_arithmetic_qualified_import_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`

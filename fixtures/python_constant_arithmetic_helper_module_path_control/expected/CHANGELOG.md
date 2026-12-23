# Golden Output Changes

## Pending — python_constant_arithmetic_helper_module_path_control (1)

Reason:
RIPR-SPEC-0028: #16973 the gate fails closed on imports; an alias, a helper module or conftest keeps the change exposed

Command:
`cargo xtask goldens bless python_constant_arithmetic_helper_module_path_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_constant_arithmetic_helper_module_path_control (2)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless python_constant_arithmetic_helper_module_path_control --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_constant_arithmetic_helper_module_path_control (3)

Reason:
RIPR-SPEC-0224: among tied exact assertions the cited row is the one observing the changed owner call (#6910 item 5); class, stages and counts unchanged

Command:
`cargo xtask goldens bless python_constant_arithmetic_helper_module_path_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

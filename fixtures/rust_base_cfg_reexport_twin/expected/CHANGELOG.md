# Golden Output Changes

## Pending — rust_base_cfg_reexport_twin (1)

Reason:
RIPR-SPEC-0197: pin propagation on a re-export with a base-only cfg twin (#16158)

Command:
`cargo xtask goldens bless rust_base_cfg_reexport_twin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_base_cfg_reexport_twin (2)

Reason:
RIPR-SPEC-0219: #20220 drops assertion affinity for removed lines that sat on a function's lines; the removed test-only twin's lines keep static_unknown with no related test

Command:
`cargo xtask goldens bless rust_base_cfg_reexport_twin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_base_cfg_reexport_twin (3)

Reason:
RIPR-SPEC-0197: the cfg twin limit is named for a whole-body boolean (#21084)

Command:
`cargo xtask goldens bless rust_base_cfg_reexport_twin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

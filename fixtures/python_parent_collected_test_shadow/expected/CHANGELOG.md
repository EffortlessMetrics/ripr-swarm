# Golden Output Changes

## Pending — python_parent_collected_test_shadow (1)

Reason:
RIPR-SPEC-0028: parent collected test module shadow control for #14083

Command:
`cargo xtask goldens bless python_parent_collected_test_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`
- `expected/human.txt`

## Pending — python_parent_collected_test_shadow (2)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless python_parent_collected_test_shadow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_parent_collected_test_shadow (3)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless python_parent_collected_test_shadow --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_parent_collected_test_shadow (4)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless python_parent_collected_test_shadow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_parent_collected_test_shadow (5)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; a Python or TypeScript finding's no-repair-start line names the missing Git base instead of a Rust-only spot list (#17401)

Command:
`cargo xtask goldens bless python_parent_collected_test_shadow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_parent_collected_test_shadow (6)

Reason:
RIPR-SPEC-0028: a Python finding a base would not start says it has no startable repair packet instead of pointing at --base (#17401, #17605 review)

Command:
`cargo xtask goldens bless python_parent_collected_test_shadow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_parent_collected_test_shadow (7)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

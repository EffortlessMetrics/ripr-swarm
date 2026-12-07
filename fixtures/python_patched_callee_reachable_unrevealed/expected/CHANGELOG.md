# Golden Output Changes

## Pending

Reason:
RIPR-SPEC-0429: #16963 heuristic-only related test uses heuristic_related_test_only cap instead of no_related_test

Command:
`cargo xtask goldens bless python_patched_callee_reachable_unrevealed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_patched_callee_reachable_unrevealed (1)

Reason:
RIPR-SPEC-0028: first Python reachable_unrevealed golden; every related test patches the changed callee rate_for itself so none runs the changed code (#13632)

Command:
`cargo xtask goldens bless python_patched_callee_reachable_unrevealed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_patched_callee_reachable_unrevealed (2)

Reason:
RIPR-SPEC-0028: re-blessed on current main, whose human summary now marks the reached-but-not-noticed count as held through a test link ripr could not confirm; the classification and check.json are unchanged (#12922)

Command:
`cargo xtask goldens bless python_patched_callee_reachable_unrevealed --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_patched_callee_reachable_unrevealed (3)

Reason:
RIPR-SPEC-0008: add SARIF and GitHub annotation goldens for the Python class covered by the cross-surface conformance test (#12925)

Command:
`cargo xtask goldens bless python_patched_callee_reachable_unrevealed --reason "..."`

Updated:
- `expected/sarif.json`
- `expected/github.txt`

## Pending — python_patched_callee_reachable_unrevealed (4)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless python_patched_callee_reachable_unrevealed --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_patched_callee_reachable_unrevealed (5)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_patched_callee_reachable_unrevealed --reason "..."`

Updated:
- `expected/human.txt`

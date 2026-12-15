# Golden Output Changes

## Pending — python_local_receiver_other_branch_weak (1)

Reason:
RIPR-SPEC-0108: real-repo honesty pair from #17495 (python_local_receiver_other_branch_weak), #17412. Re-blessed after main began reading the changed `pre = "0"` inside the `token == ""` arm as a predicate-boundary gap with a direct-aligned repair card; the class stays weakly_exposed.

Command:
`cargo xtask goldens bless python_local_receiver_other_branch_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_local_receiver_other_branch_weak (2)

Reason:
RIPR-SPEC-0108: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_local_receiver_other_branch_weak --reason "..."`

Updated:
- `expected/human.txt`

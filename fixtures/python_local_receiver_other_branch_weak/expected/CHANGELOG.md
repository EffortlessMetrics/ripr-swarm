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
RIPR-SPEC-0122: a patch-only (--diff, no --base) check names the missing base as the reason no gap-bound repair start is offered, instead of the Rust-only seam inventory or an incomplete packet (#17363)

Command:
`cargo xtask goldens bless python_local_receiver_other_branch_weak --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_local_receiver_other_branch_weak (3)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

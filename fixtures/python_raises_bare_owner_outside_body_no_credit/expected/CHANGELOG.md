# Golden Output Changes

## Pending — python_raises_bare_owner_outside_body_no_credit (3)

Reason:
The verify line is platform-rendered: `rooted_pytest_action` returns None on
Windows, so the Windows-blessed text carried the unverified suggested command.
Hosted (non-Windows) output renders the rooted Bash action, matching the other
Python fixtures. No finding, class, or command content changed.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_raises_bare_owner_outside_body_no_credit (1)

Reason:
RIPR-SPEC-0108: bare owner named only outside the exception body stays weakly_exposed (#14267)

Command:
`cargo xtask goldens bless python_raises_bare_owner_outside_body_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_raises_bare_owner_outside_body_no_credit (2)

Reason:
RIPR-SPEC-0108: bare owner named only outside the exception body stays weakly_exposed (#14267)

Command:
`cargo xtask goldens bless python_raises_bare_owner_outside_body_no_credit --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_raises_bare_owner_outside_body_no_credit (4)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_raises_bare_owner_outside_body_no_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_raises_bare_owner_outside_body_no_credit (5)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_raises_bare_owner_outside_body_no_credit --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_raises_bare_owner_outside_body_no_credit (6)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless python_raises_bare_owner_outside_body_no_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_raises_bare_owner_outside_body_no_credit (7)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless python_raises_bare_owner_outside_body_no_credit --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_raises_bare_owner_outside_body_no_credit (8)

Reason:
RIPR-SPEC-0238:superseded-alignment-reason-field

Command:
`cargo xtask goldens bless python_raises_bare_owner_outside_body_no_credit --reason "..."`

Updated:
- `expected/check.json`

## Pending — python_raises_bare_owner_outside_body_no_credit (9)

Reason:
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless python_raises_bare_owner_outside_body_no_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_raises_bare_owner_outside_body_no_credit (10)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a Python or TypeScript finding's no-repair-start line names the missing Git base instead of a Rust-only spot list (#17401)

Command:
`cargo xtask goldens bless python_raises_bare_owner_outside_body_no_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_raises_bare_owner_outside_body_no_credit (11)

Reason:
RIPR-SPEC-0238: a Python finding a base would not start says it has no startable repair packet instead of pointing at --base (#17401, #17605 review)

Command:
`cargo xtask goldens bless python_raises_bare_owner_outside_body_no_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_raises_bare_owner_outside_body_no_credit (12)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_raises_bare_owner_outside_body_no_credit (13)

Reason:
RIPR-SPEC-0238: a caught error compared with a value that follows it (#20586)

Command:
`cargo xtask goldens bless python_raises_bare_owner_outside_body_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

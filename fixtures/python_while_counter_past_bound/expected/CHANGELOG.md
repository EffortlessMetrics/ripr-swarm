# Golden Output Changes

## Pending — python_while_counter_past_bound (1)

Reason:
RIPR-SPEC-0028: issue 9733 native old and edited countdown(-2) both return [], so the empty-list oracle cannot discriminate the rebound boundary

Command:
`cargo xtask goldens bless python_while_counter_past_bound --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_while_counter_past_bound (2)

Reason:
RIPR-SPEC-0028: retain the full human projection required by the honesty corpus's class and oracle invariants.

Command:
`cp target/ripr/fixtures/python_while_counter_past_bound/human-full.txt fixtures/python_while_counter_past_bound/expected/human-full.txt`

Updated:
- `expected/human-full.txt`, retained from the same native golden run as entry (1); production is unchanged between that run and this evidence-only addition. No fresh golden execution is claimed by this copy.

## Pending — python_while_counter_past_bound (3)

Reason:
RIPR-SPEC-0028: refresh compact human wrapping and explanatory legend after main output changes; JSON verdict and full human evidence remain unchanged.

Command:
`cargo xtask goldens bless python_while_counter_past_bound --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_while_counter_past_bound (4)

Reason:
RIPR-SPEC-0028 refresh human summary wording to current renderer

Command:
`cargo xtask goldens bless python_while_counter_past_bound --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_while_counter_past_bound (5)

Reason:
RIPR-SPEC-0122 plain wording: non-Rust terminal says spot list / missing check, Python preview next step says missing check (#11619)

Command:
`cargo xtask goldens bless python_while_counter_past_bound --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_while_counter_past_bound (6)

Reason:
RIPR-SPEC-0122 / #10692: plain wording for the stage legend, evidence row and repair-start refusal on the integrated tree

Command:
`cargo xtask goldens bless python_while_counter_past_bound --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_while_counter_past_bound (7)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless python_while_counter_past_bound --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_while_counter_past_bound (8)

Reason:
RIPR-SPEC-0026: Python preview findings carry per-finding confidence_basis (#12419)

Command:
`cargo xtask goldens bless python_while_counter_past_bound --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_while_counter_past_bound (9)

Reason:
RIPR-SPEC-0001: Python explain puts Next step before the repair card and drops the duplicated Weakness restatement (#11926)

Command:
`cargo xtask goldens bless python_while_counter_past_bound --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_while_counter_past_bound (10)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless python_while_counter_past_bound --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_while_counter_past_bound (11)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless python_while_counter_past_bound --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_while_counter_past_bound (12)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_while_counter_past_bound --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_while_counter_past_bound (13)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_while_counter_past_bound --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_while_counter_past_bound (14)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless python_while_counter_past_bound --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_while_counter_past_bound (15)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless python_while_counter_past_bound --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_while_counter_past_bound (16)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless python_while_counter_past_bound --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_while_counter_past_bound (17)

Reason:
RIPR-SPEC-0122: a patch-only (--diff, no --base) check names the missing base as the reason no gap-bound repair start is offered, instead of the Rust-only seam inventory or an incomplete packet (#17363)

Command:
`cargo xtask goldens bless python_while_counter_past_bound --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_while_counter_past_bound (18)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

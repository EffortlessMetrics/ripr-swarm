# Golden Output Changes

## Pending — fixture_receiver_unread_data (1)

Reason:
RIPR-SPEC-0240: cfg-pruned tuples and raw competing receiver methods retain fixture opacity; native old/new assertions pass while the pre-repair CLI falsely exposed both findings.

Command:
`cargo xtask goldens bless fixture_receiver_unread_data --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — fixture_receiver_unread_data (2)

Reason:
RIPR-SPEC-0240: retain both unread fixture refusals in JSON and complete human output for the independent honesty assertions.

Command:
`cargo xtask goldens bless fixture_receiver_unread_data --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — fixture_receiver_unread_data (3)

Reason:
RIPR-SPEC-0240: human summary wording re-blessed after merging origin/main (formatting only; no classification change)

Command:
`cargo xtask goldens bless fixture_receiver_unread_data --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — fixture_receiver_unread_data (4)

Reason:
RIPR-SPEC-0122: plain wording for seam and state token in the check digest

Command:
`cargo xtask goldens bless fixture_receiver_unread_data --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — fixture_receiver_unread_data (5)

Reason:
RIPR-SPEC-0122: plain wording for the Evidence stage name and the stage and state legend in the check digest (#10692)

Command:
`cargo xtask goldens bless fixture_receiver_unread_data --reason "..."`

Updated:
- `expected/human.txt`

## Pending — fixture_receiver_unread_data (6)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless fixture_receiver_unread_data --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — fixture_receiver_unread_data (7)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless fixture_receiver_unread_data --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — fixture_receiver_unread_data (8)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless fixture_receiver_unread_data --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — fixture_receiver_unread_data (9)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless fixture_receiver_unread_data --reason "..."`

Updated:
- `expected/human.txt`

## Pending — fixture_receiver_unread_data (10)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless fixture_receiver_unread_data --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — fixture_receiver_unread_data (11)

Reason:
RIPR-SPEC-0240: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless fixture_receiver_unread_data --reason "..."`

Updated:
- `expected/human.txt`

## Pending — fixture_receiver_unread_data (12)

Reason:
RIPR-SPEC-0122: a gap the admission policy withheld (gap_evidence_unresolved) prints no test stub or hand-written test route; its limitation guidance is the only next action (#17360)

Command:
`cargo xtask goldens bless fixture_receiver_unread_data --reason "..."`

Updated:
- `expected/human.txt`

## Pending — fixture_receiver_unread_data (13)

Reason:
RIPR-SPEC-0240: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless fixture_receiver_unread_data --reason "..."`

Updated:
- `expected/human.txt`

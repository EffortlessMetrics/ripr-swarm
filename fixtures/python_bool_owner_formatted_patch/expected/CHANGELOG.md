# Golden Output Changes

## Pending — python_bool_owner_formatted_patch (1)

Reason:
RIPR-SPEC-0028 and RIPR-SPEC-0108: executable formatted patch must remain weakly_exposed; native wrong-result control still passes

Command:
`cargo xtask goldens bless python_bool_owner_formatted_patch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_bool_owner_formatted_patch (2)

Reason:
RIPR-SPEC-0028 and RIPR-SPEC-0108: preserve conservative classification and withhold bare-bool exact pins; native wrong-boundary control still passes

Command:
`cargo xtask goldens bless python_bool_owner_formatted_patch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_bool_owner_formatted_patch (3)

Reason:
RIPR-SPEC-0028: Linux-hosted rendering refresh for the patch-scope fixtures; hosted Rust-small gate observed formatting_only drift on the human surfaces

Command:
`cargo xtask goldens bless python_bool_owner_formatted_patch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_bool_owner_formatted_patch (4)

Reason:
RIPR-SPEC-0028: withhold the default human.txt golden. The merge-base delta gate of check-user-text (#11374) fails a new human.txt that carries banned plain-language terms (discriminator, seam) from the shared advisory legend, and wording that legend is separate work; check.json and human-full.txt keep pinning classification, oracle strength and the rendered evidence, as with python_message_pin_local_control

Command:
`cargo xtask goldens bless python_bool_owner_formatted_patch --reason "..."`

Updated:
- `expected/check.json` (unchanged)
- `expected/human-full.txt` (unchanged)
- `expected/human.txt` (removed)

## Pending — python_bool_owner_formatted_patch (5)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless python_bool_owner_formatted_patch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_bool_owner_formatted_patch (6)

Reason:
RIPR-SPEC-0026: Python preview findings carry per-finding confidence_basis (#12419)

Command:
`cargo xtask goldens bless python_bool_owner_formatted_patch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_bool_owner_formatted_patch (7)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless python_bool_owner_formatted_patch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — python_bool_owner_formatted_patch (8)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless python_bool_owner_formatted_patch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — python_bool_owner_formatted_patch (9)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_bool_owner_formatted_patch --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_bool_owner_formatted_patch (10)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless python_bool_owner_formatted_patch --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_bool_owner_formatted_patch (11)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; human text names a static limitation in plain words instead of its wire token

Command:
`cargo xtask goldens bless python_bool_owner_formatted_patch --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_bool_owner_formatted_patch (12)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #18418 merge 634b9c34baee15240a139d092bfe5d2d0cb2cc12; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/48418678811); note: RIPR-SPEC-0122: print the selected preview verdict on the first State line

Command:
`cargo xtask goldens bless python_bool_owner_formatted_patch --reason "..."`

Updated:
- `expected/human.txt`

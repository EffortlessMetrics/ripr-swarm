# Golden Output Changes

## Pending — classify_opaque_signals (1)

Reason:
RIPR-SPEC-0009: pin pre-refactor opaque signal disclosures for #3023

Command:
`cargo xtask goldens bless classify_opaque_signals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending - classify_opaque_signals (2)

Blessed against main:
`96707c06f81ade04bc55322ec816dd91d64a3eb2` (merged into this branch as
`3ee69dcc9c`; `git merge-base --is-ancestor 96707c06f8 HEAD` is 0, and
`git rev-list --left-right --count origin/main...HEAD` is `0 4`).

Reason:
RIPR-SPEC-0009: re-pin the opaque-signal disclosure baseline against current main; evidence_path became evidence_stages and the state wording moved, classification, exposed counts and stop reasons unchanged

Command:
`cargo xtask goldens bless classify_opaque_signals --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — classify_opaque_signals (3)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless classify_opaque_signals --reason "..."`

Updated:
- `expected/human.txt`

## Pending — classify_opaque_signals (4)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless classify_opaque_signals --reason "..."`

Updated:
- `expected/human.txt`

## Pending — classify_opaque_signals (5)

Reason:
RIPR-SPEC-0009: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless classify_opaque_signals --reason "..."`

Updated:
- `expected/human.txt`

# Golden Output Changes

## Pending — helper_chain_method_entry (1)

Reason:
RIPR-SPEC-0159: method-hop entry pin credits private method through public entry (#5352)

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — helper_chain_method_entry (2)

Reason:
RIPR-SPEC-0159: main added the no-repair-start line to human output; formatting only

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — helper_chain_method_entry (3)

Reason:
RIPR-SPEC-0159: formatting-only, main's no-repair-start line now names missing evidence

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — helper_chain_method_entry (4)

Reason:
RIPR-SPEC-0122: #9373 item 1 selected Evidence legend coverage for the newly accepted method-entry fixture, preserving its current facts and all five stage values.

Operation:
Manual edit: inserted the existing five-line bounded Evidence legend immediately after the selected Evidence line.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — helper_chain_method_entry (5)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — helper_chain_method_entry (6)

Reason:
RIPR-SPEC-0122: state the missing evidence and the rerun for a not-ready repair route instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — helper_chain_method_entry (7)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — helper_chain_method_entry (8)

Reason:
RIPR-SPEC-0122: plain-language repair-route refusal names the missing evidence without internal fact codes (#10644)

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — helper_chain_method_entry (9)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — helper_chain_method_entry (10)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — helper_chain_method_entry (11)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — helper_chain_method_entry (12)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — helper_chain_method_entry (13)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — helper_chain_method_entry (14)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — helper_chain_method_entry (15)

Reason:
RIPR-SPEC-0122: the all-clear Start here says no test gap was found and that nothing is needed (#14080); human text only, check.json unchanged

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — helper_chain_method_entry (16)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/human.txt`

## Pending — helper_chain_method_entry (17)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/human.txt`

## Pending — helper_chain_method_entry (18)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — helper_chain_method_entry (19)

Reason:
RIPR-SPEC-0159: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/human.txt`

## Pending — helper_chain_method_entry (20)

Reason:
RIPR-SPEC-0159: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless helper_chain_method_entry --reason "..."`

Updated:
- `expected/human.txt`

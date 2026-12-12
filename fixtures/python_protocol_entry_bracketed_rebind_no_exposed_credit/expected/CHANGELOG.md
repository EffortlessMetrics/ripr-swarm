# Golden Output Changes

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (1)

Reason:
RIPR-SPEC-0028: pin the #9178 bracketed-rebind protocol-entry fixture

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

Re-bless after merging main (#9722): the dunder-protocol abstention now reports
`static_unknown` with `dynamic_dispatch_unresolved` for this still-uncredited
rebind; the weak heuristic relation is unchanged.

Re-bless `expected/human.txt` after merging main (#9657): the default human report
now prints the five-line Evidence stage and state legend after Evidence. Only
those five lines are added; classification, stages and evidence are unchanged.

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (2)

Reason:
RIPR-SPEC-0122: compose the bounded Summary terms legend from #10004 with the protocol-entry fixture from #9207; add only its two short-human legend lines, preserving JSON, full-human output, stimulus and classification.

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (3)

Reason:
RIPR-SPEC-0319: human-full gains a Next line under static limitations and stop reasons

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (4)

Reason:
RIPR-SPEC-0122: digest missing-discriminator prose wraps instead of one_line clipping (#4323 parity); the ellipsized cut dropped the operative tail silently

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (5)

Reason:
RIPR-SPEC-0122: name the no-canonical-gap recovery instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (6)

Reason:
RIPR-SPEC-0122: state only that the finding has no canonical gap, without a discriminator claim (#9244)

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (7)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (8)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (9)

Reason:
RIPR-SPEC-0028 (#9531): preserve the original receiver-rebinding subject and add six non-adjacent, outer/chained and inline for/with header controls. Independent actual-output assertions require seven related subjects, one static_unknown finding, zero exposed findings and no protocol_entry_call; retain the current main classification and rendering contracts.

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (10)

Reason:
RIPR-SPEC-0122: no-gap-ID refusal wording re-blessed now that the goldens gate compares it verbatim (#12003)

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (11)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (12)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (13)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (14)

Reason:
RIPR-SPEC-0026: Python preview findings carry per-finding confidence_basis (#12419)

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (15)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (16)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged
RIPR-SPEC-0028: preserve no-exposed-credit output for eleven receiver-rebinding subjects, including multiline targets and split headers

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (17)

Reason:
RIPR-SPEC-0423: merge of origin/main union re-bless; additive evidence_stages rows combined with main-side bless entries

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (18)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (19)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (20)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (21)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (22)

Reason:
RIPR-SPEC-0311: Python preview findings without a canonical gap name the packet state and Safe next action instead of claiming no gap ID (#17046)

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "RIPR-SPEC-0311: Python preview findings without a canonical gap name the packet state and Safe next action instead of claiming no gap ID (#17046)"`

Updated:
- `expected/human.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (23)

Reason:
RIPR-SPEC-0224: project the selected related-test observer or disclose that no eligible row identifies one (#15347).

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (24)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (25)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; human text names a static limitation in plain words instead of its wire token

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (26)

Reason:
RIPR-SPEC-0028: explain related test matches when ripr cannot name a test that would notice the change (#17440 item 6)

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_protocol_entry_bracketed_rebind_no_exposed_credit (27)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #18418 merge 634b9c34baee15240a139d092bfe5d2d0cb2cc12; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/48418678811); note: RIPR-SPEC-0122: print the selected preview verdict on the first State line

Command:
`cargo xtask goldens bless python_protocol_entry_bracketed_rebind_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`

# Golden Output Changes

## Pending — owner_return_pin_pointer_mask_unexercised (1)

Reason:
RIPR-SPEC-0197 / #9478: retain the confirmed typed-pointer masked-input counterexample; 0x1234 leaves bit 0x80 clear so neutral 0xff and narrower 0x7f both return 0x34. Matched native controls execute one test each; all-bit controls kill the narrower mask. No exposure promotion is allowed.

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (2)

Reason:
RIPR-SPEC-0122 and RIPR-SPEC-0197: Refresh the candidate-owned human snapshots for the
accepted Evidence stage/state legend (#9657, #9373 item 1). Exact main0071b67c and the
pointer candidate450cf627 emit the same five-line legend on all seven supplied inputs.
Only this bounded legend is added; check JSON, source inputs, diffs, nonpromotion
assertions and classifications are unchanged (#9478).

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (3)

Reason:
RIPR-SPEC-0122 and RIPR-SPEC-0197: Preserve the accepted Summary count-term legend
(#10004, #9244 item 4) in the seven pointer-owned bounded human snapshots. Exact
mainad1e3bb7 and pointer9342d1d5 native producers each emit these two lines on all seven
inputs. Only that accepted legend is added; check JSON, source inputs, diffs,
nonpromotion assertions and classifications are unchanged (#9478).

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (4)

Reason:
Conditional ReturnValue guidance when an exact assertion exists (RIPR-SPEC-0259, #8954); aligned tail-return and semicolon effect fixtures (RIPR-SPEC-0094)

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (5)

Reason:
RIPR-SPEC-0122: state that no seam binds the finding and name the Next step instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (6)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (5)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: #10192 displays hidden finding kind/reason, exact ambiguous seam choices, and evidence-specific unresolved-edge guidance; verdict, stage, identity and oracle fields stay unchanged (independently compared against actual JSON).

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (7)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (8)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (9)

Reason:
RIPR-SPEC-0122: #10691 plain wording for the default digest's missing-assertion entry and the catch-all change type

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (10)

Reason:
RIPR-SPEC-0122 plain wording for the check screen's whole-seam/untied-spot refusals (#11619)
RIPR-SPEC-0152: base-side findings (base_deleted, moved_or_renamed) carry the not-a-candidate-edit-target refusal as their next step instead of test advice (#11905)

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (11)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (12)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (13)

Reason:
RIPR-SPEC-0122: render the missing check in plain language

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (14)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (15)

Reason:
RIPR-SPEC-0083: #13037 default missing-check line says no assertion was tied to the changed value when the next step says an exact assertion exists

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (16)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (17)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (18)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (19)

Reason:
RIPR-SPEC-0001: #7807 a removed line read as static_unknown only for lack of context is not reported again when its block replacement's modeled probe carries the whole removed text as before

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (20)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (21)

Reason:
RIPR-SPEC-0197: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/human.txt`

## Pending — owner_return_pin_pointer_mask_unexercised (22)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless owner_return_pin_pointer_mask_unexercised --reason "..."`

Updated:
- `expected/human.txt`

# Golden Output Changes

## Pending — rust_transitive_reach_same_name_other_type (1)

Reason:
RIPR-SPEC-0115: a unit test calling an unrelated type's same-named method no longer outranks the integration witness (#5481)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_transitive_reach_same_name_other_type (2)

Reason:
RIPR-SPEC-0115: pin the named witness in full human output (#5481)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (3)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted. The three inherited config_identity drifts in wrapper_seam_callee_call_attribution reproduce on the base and are not part of this blessing.

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (4)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted.

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (5)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (6)

Reason:
RIPR-SPEC-0122: a predicate's before is cut to the same span as its after (#6995)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (7)

Reason:
RIPR-SPEC-0122 #5471: stub route printed only when the resolver yields a stub, with --kind; refusal or nothing otherwise (merge re-bless)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (8)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (9)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (10)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (11)

Reason:
RIPR-SPEC-0122: no_static_path Weakness list no longer restates the Evidence block (#9033)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (12)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (13)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (14)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — rust_transitive_reach_same_name_other_type (15)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (16)

Reason:
RIPR-SPEC-0319: unresolved-edge next steps are conditional on a test being able to name the owner

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (17)

Reason:
RIPR-SPEC-0122: name the no-canonical-gap recovery instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (18)

Reason:
RIPR-SPEC-0122: state only that the finding has no canonical gap, without a discriminator claim (#9244)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (19)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (16)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: #10192 displays hidden finding kind/reason, exact ambiguous seam choices, and evidence-specific unresolved-edge guidance; verdict, stage, identity and oracle fields stay unchanged (independently compared against actual JSON).

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (20)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (21)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: compose landed main fixture rows with 10192 hidden-row kind/reason naming and typed unresolved-edge guidance; JSON findings, classes, oracles and recommendations unchanged (golden-drift cosmetic-only)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (22)

Reason:
RIPR-SPEC-0122: no-gap-ID refusal wording re-blessed now that the goldens gate compares it verbatim (#12003)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (23)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (24)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (25)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (26)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (27)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_transitive_reach_same_name_other_type (28)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (29)

Reason:
RIPR-SPEC-0115: plain-words next step drops the internal analyzer route name (#15309)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (30)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_transitive_reach_same_name_other_type (31)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (32)

Reason:
RIPR-SPEC-0114: a no_static_path finding whose producer names an untraced test path says so in the Summary count and Why line instead of claiming no test reaches the change

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_transitive_reach_same_name_other_type (33)

Reason:
RIPR-SPEC-0115: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_transitive_reach_same_name_other_type (34)

Reason:
RIPR-SPEC-0118: qualify the unresolved-edge next step to tests through the public API (#17789)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (35)

Reason:
RIPR-SPEC-0114: limitation_first_unresolved_edge appends the helper-chain resolver's first failing edge (#18010); class, reach and witness unchanged

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (36)

Reason:
RIPR-SPEC-0114: #18010 review repair - the limitation suffix names where the owner's helper chain stops, not a first failing edge

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_transitive_reach_same_name_other_type (37)

Reason:
RIPR-SPEC-0114: #18010 helper-chain stop suffix re-blessed on main's public-API next-step wording (#17789)

Command:
`cargo xtask goldens bless rust_transitive_reach_same_name_other_type --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

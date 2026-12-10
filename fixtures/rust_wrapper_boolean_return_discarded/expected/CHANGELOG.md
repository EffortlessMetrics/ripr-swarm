# Golden Output Changes

## Pending — rust_wrapper_boolean_return_discarded (1)

Reason:
RIPR-SPEC-0186 #9849: exact wrapper assertions cannot observe a discarded private boolean return; both findings retain helper_result_not_forwarded

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (2)

Reason:
Align this branch-only fixture with the current upstream human renderer: include
the bounded Evidence stage/state legend and omit the observation_unverified
implementation marker from the human-full summary. Exact-base e68fbeb and
candidate 1ac7968 producer replays give identical human output and parsed JSON.
Both findings remain propagation_unknown with helper_result_not_forwarded;
check.json, fixture inputs, canonical gap IDs and runtime controls are unchanged.

Command:
Targeted producer-bound replay of `ripr check --root
fixtures/rust_wrapper_boolean_return_discarded/input --diff
fixtures/rust_wrapper_boolean_return_discarded/diff.patch --mode fast`, with
JSON, human and human-full surfaces and the shared fixture cwd/LF normalization.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (3)

Reason:
Compose main ad1e3bb's renderer with this candidate and include the two fixed
Summary terms lines added by #10004 after the stage/state legend. This aligns
the branch-only fixture with the same renderer as main's existing fixtures;
no classification, JSON, input or canonical ID change is intended. The prior
e68fbeb/1ac7968 replay covers the earlier renderer only; this composition needs
its own producer-bound replay before qualification.

Validation command:
Targeted producer-bound replay of `ripr check --root
fixtures/rust_wrapper_boolean_return_discarded/input --diff
fixtures/rust_wrapper_boolean_return_discarded/diff.patch --mode fast`, checking
JSON, human and human-full against the integrated renderer and unchanged JSON.

Updated:
- `expected/human.txt`

## Pending — rust_wrapper_boolean_return_discarded (4)

Reason:
RIPR-SPEC-0186: test moved to tests/api.rs so the guard keeps helper-chain reach while #10279 is open; classification unchanged (2 propagation_unknown)

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (5)

Reason:
RIPR-SPEC-0186: human limitation line now wraps instead of truncating after #10258; classification unchanged

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (6)

Reason:
RIPR-SPEC-0122: state the missing evidence and the rerun for a not-ready repair route instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (7)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (8)

Reason:
RIPR-SPEC-0122: plain-language repair-route refusal names the missing evidence without internal fact codes (#10644)

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## 2026-10-26 — RIPR-SPEC-0118 / #10192 receiving composition

- `human.txt`: name kind and reason on every listed hidden row, preserving currentness and the selected finding. JSON and registered full-human expectations are unchanged.
- Proof: this fixture passes on exact main `aeeeddacd1e24f3b04e713572717e7b172966431`; native receiving producer `a3946a7f1002ae6f069cd18fb4ed45454667b326` emitted the intended presentation before the expectation repair. No verdict or supported-repair claim is added.

## Pending — rust_wrapper_boolean_return_discarded (9)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (10)

Reason:
RIPR-SPEC-0122: incomplete evidence stage tokens render as plain words in the human repair advisory (#11025)

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (11)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (12)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (13)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (14)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (15)

Reason:
RIPR-SPEC-0186: plain same_test_pairing_missing summary; exact summary values only, existing evidence prose sort retained; classifications, IDs, counts, oracle fields and recommendations unchanged

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (16)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (17)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (18)

Reason:
RIPR-SPEC-0122: the check digest states each fact once (no Why hint the Analyzer limit line repeats; no stage detail that repeats the missing-evidence line)

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (19)

Reason:
RIPR-SPEC-0003: the unknown-class next-step hedge is shorter and keeps its runner and may-remain-unknown caveats (#14308)

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (20)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_wrapper_boolean_return_discarded (21)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_wrapper_boolean_return_discarded (22)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_wrapper_boolean_return_discarded (23)

Reason:
RIPR-SPEC-0186: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_wrapper_boolean_return_discarded (24)

Reason:
RIPR-SPEC-0186: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_wrapper_boolean_return_discarded --reason "..."`

Updated:
- `expected/human.txt`

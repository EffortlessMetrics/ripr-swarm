# Golden Output Changes

## Pending — typescript_then_function_scoped_var_shadow (1)

Reason:
RIPR-SPEC-0246 rule 2 and RIPR-SPEC-0108: a nested block var shadows the
callback receiver at function scope; actual wrong-owner Vitest controls pass,
so the local fake assertion cannot promote the imported owner (#6798).

Command:
`ripr check --root fixtures/typescript_then_function_scoped_var_shadow/input --diff fixtures/typescript_then_function_scoped_var_shadow/diff.patch --format json --mode fast`

Scoped JSON, human and human-full projections use the repository's cwd,
newline and canonical-next-action normalization. Aggregate goldens/honesty
gates were not executed in this lane.

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_then_function_scoped_var_shadow (2)

Reason:
RIPR-SPEC-0246: re-rendered on the merged renderer (bounded-evidence legend, canonical_gap_id, renamed summary wording); classification unchanged

Command:
`cargo xtask goldens bless typescript_then_function_scoped_var_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_then_function_scoped_var_shadow (3)

Reason:
RIPR-SPEC-0246: re-render after merging main; plain wording for TypeScript preview check text (#11619)

Command:
`cargo xtask goldens bless typescript_then_function_scoped_var_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_then_function_scoped_var_shadow (4)

Reason:
RIPR-SPEC-0122: plain wording for the Evidence stage name and the stage and state legend in the check digest (#10692)

Command:
`cargo xtask goldens bless typescript_then_function_scoped_var_shadow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_then_function_scoped_var_shadow (5)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless typescript_then_function_scoped_var_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_then_function_scoped_var_shadow (6)

Reason:
RIPR-SPEC-0088: retain source-file provenance for advisory TypeScript-family unknown findings; verdicts and repair authority unchanged (#12930)

Command:
`cargo xtask goldens bless typescript_then_function_scoped_var_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_then_function_scoped_var_shadow (7)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless typescript_then_function_scoped_var_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_then_function_scoped_var_shadow (8)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless typescript_then_function_scoped_var_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_then_function_scoped_var_shadow (9)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless typescript_then_function_scoped_var_shadow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_then_function_scoped_var_shadow (10)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless typescript_then_function_scoped_var_shadow --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — typescript_then_function_scoped_var_shadow (11)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless typescript_then_function_scoped_var_shadow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_then_function_scoped_var_shadow (12)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless typescript_then_function_scoped_var_shadow --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — typescript_then_function_scoped_var_shadow (13)

Reason:
RIPR-SPEC-0311: check names the preview packet state instead of claiming the finding has no gap ID (#16326)

Command:
`cargo xtask goldens bless typescript_then_function_scoped_var_shadow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_then_function_scoped_var_shadow (14)

Reason:
RIPR-SPEC-0114 RIPR-SPEC-0246 (#17084): name the traced test edge instead of no related test; static_unknown cannot show an assertion is unneeded

Command:
`cargo xtask goldens bless typescript_then_function_scoped_var_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_then_function_scoped_var_shadow (15)

Reason:
RIPR-SPEC-0246: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless typescript_then_function_scoped_var_shadow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_then_function_scoped_var_shadow (16)

Reason:
RIPR-SPEC-0122: the no-repair-start line of a static_unknown TypeScript/JavaScript finding asks for the hand check its Next step names, not a new assertion (#19440)

Command:
`cargo xtask goldens bless typescript_then_function_scoped_var_shadow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_then_function_scoped_var_shadow (17)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless typescript_then_function_scoped_var_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

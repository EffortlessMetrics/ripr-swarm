# Golden Output Changes

## Pending — typescript_tsc_outdir_committed_emit_control (1)

Reason:
RIPR-SPEC-0099: #17559 committed emitted outDir file keeps the lexical module (control)

Command:
`cargo xtask goldens bless typescript_tsc_outdir_committed_emit_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_tsc_outdir_committed_emit_control (2)

Reason:
RIPR-SPEC-0099: #17559 human-full golden for the honesty corpus case

Command:
`cargo xtask goldens bless typescript_tsc_outdir_committed_emit_control --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — typescript_tsc_outdir_committed_emit_control (3)

Reason:
RIPR-SPEC-0099: main now renders an empty TypeScript package/workspace root as '.' in human-full limitations

Command:
`cargo xtask goldens bless typescript_tsc_outdir_committed_emit_control --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — typescript_tsc_outdir_committed_emit_control (4)

Reason:
RIPR-SPEC-0088: runner-neutral no-related-test reason; projects on mocha/node:test are not told Jest/Vitest (#18348)

Command:
`cargo xtask goldens bless typescript_tsc_outdir_committed_emit_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_tsc_outdir_committed_emit_control (5)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless typescript_tsc_outdir_committed_emit_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

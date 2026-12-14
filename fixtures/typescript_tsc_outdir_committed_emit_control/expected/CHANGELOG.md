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
RIPR-SPEC-0099: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_tsc_outdir_committed_emit_control --reason "..."`

Updated:
- `expected/human.txt`

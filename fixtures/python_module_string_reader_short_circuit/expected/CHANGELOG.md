# Golden Output Changes

## Pending — python_module_string_reader_short_circuit (1)

Reason:
RIPR-SPEC-0028 and RIPR-SPEC-0108: retain the confirmed false-`and` reader
counterexample as a nonempty, non-promoting finding. The baseline credited
the old-value conjunct even though the reader is never called.

Command:
`ripr check --root fixtures/python_module_string_reader_short_circuit/input --diff fixtures/python_module_string_reader_short_circuit/diff.patch --mode fast --json`

The same command used `--legend` for `human.txt` and `--format human-full`
for `human-full.txt`. Capture used the verified native artifact for
`bb525546ad7af224503d57a4a6de717cb5b877aa`, `RAYON_NUM_THREADS=1` and one fresh
shared fixture cache. Only the repository fixture normalizations were
applied: remove the optional canonical-next-action/language-completeness
members, normalize the root closer, and replace the checkout prefix with
`<cwd>/`. Source text and input digests were preserved. No local
`cargo xtask goldens bless` execution is claimed.

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_module_string_reader_short_circuit (2)

Reason:
Main added the staged evidence_stages rows (RIPR-SPEC-0423) to check.json; re-bless the Python module string reader fixtures so the golden carries them. Verdict, reach and repair state are unchanged.

Command:
`cargo xtask goldens bless python_module_string_reader_short_circuit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_module_string_reader_short_circuit (3)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_module_string_reader_short_circuit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_module_string_reader_short_circuit (4)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_module_string_reader_short_circuit --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_module_string_reader_short_circuit (5)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless python_module_string_reader_short_circuit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_module_string_reader_short_circuit (6)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless python_module_string_reader_short_circuit --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_module_string_reader_short_circuit (7)

Reason:
RIPR-SPEC-0311: Python preview findings without a canonical gap name the packet state and Safe next action instead of claiming no gap ID (#17046)

Command:
`cargo xtask goldens bless python_module_string_reader_short_circuit --reason "RIPR-SPEC-0311: Python preview findings without a canonical gap name the packet state and Safe next action instead of claiming no gap ID (#17046)"`

Updated:
- `expected/human.txt`

## Pending — python_module_string_reader_short_circuit (8)

Reason:
RIPR-SPEC-0224: project the selected related-test observer or disclose that no eligible row identifies one (#15347).

Command:
`cargo xtask goldens bless python_module_string_reader_short_circuit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_module_string_reader_short_circuit (9)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless python_module_string_reader_short_circuit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_module_string_reader_short_circuit (10)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; human text names a static limitation in plain words instead of its wire token

Command:
`cargo xtask goldens bless python_module_string_reader_short_circuit --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_module_string_reader_short_circuit (11)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless python_module_string_reader_short_circuit --reason "..."`

Updated:
- `expected/human.txt`

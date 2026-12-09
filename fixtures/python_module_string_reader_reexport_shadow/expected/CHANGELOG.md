# Golden Output Changes

## Native capture — 2026-11-05

Reason:
RIPR-SPEC-0028 and RIPR-SPEC-0108: retain the independently reproduced
shadowed-reader counterexample as exactly one non-promoting finding with
unknown reach and no actionable repair or receipt command.

Commands:

- `ripr check --root fixtures/python_module_string_reader_reexport_shadow/input --diff fixtures/python_module_string_reader_reexport_shadow/diff.patch --mode fast --json`
- `ripr check --root fixtures/python_module_string_reader_reexport_shadow/input --diff fixtures/python_module_string_reader_reexport_shadow/diff.patch --mode fast --legend`
- `ripr check --root fixtures/python_module_string_reader_reexport_shadow/input --diff fixtures/python_module_string_reader_reexport_shadow/diff.patch --mode fast --format human-full`

These commands ran from a fixture capture checkout using the verified staged
native artifact. Exact source head: `24337644300ff9614f8eefea3ad569c9e325802d`.
Source tree: `08dca52574eea51e177b020272b6c388cdf9821d`.
Workflow run: `42006889189`; artifact: `13405426654`.
Binary SHA256: `a89c534fbd50abd14b2eca695493e3e7253c9bca9a41d97196c9eda17ed2657c`.
Capture used `RAYON_NUM_THREADS=1` and one fresh cache per fixture, shared by
the three surfaces. Only the repository Linux fixture normalizations from
`xtask/src/reports/fixtures.rs` at `49b9ad25e0aa45e22eca9dcc4028ca1c5252817d` were applied:
remove the optional canonical-next-action and language-completeness members,
normalize the root closer, and replace the checkout prefix with `<cwd>/`.
Source escapes, source-subject digests and remaining renderer bytes were
preserved. Human text has one final newline.

This records direct native capture. No `cargo xtask goldens bless`, fixture
gate, evidence-promotion-honesty gate, pytest or mutation execution is claimed.

Updated:

- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_module_string_reader_reexport_shadow (1)

Reason:
Main added the staged evidence_stages rows (RIPR-SPEC-0423) to check.json; re-bless the Python module string reader fixtures so the golden carries them. Verdict, reach and repair state are unchanged.

Command:
`cargo xtask goldens bless python_module_string_reader_reexport_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_module_string_reader_reexport_shadow (2)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_module_string_reader_reexport_shadow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_module_string_reader_reexport_shadow (3)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_module_string_reader_reexport_shadow --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_module_string_reader_reexport_shadow (4)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless python_module_string_reader_reexport_shadow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_module_string_reader_reexport_shadow (5)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless python_module_string_reader_reexport_shadow --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_module_string_reader_reexport_shadow (6)

Reason:
RIPR-SPEC-0311: Python preview findings without a canonical gap name the packet state and Safe next action instead of claiming no gap ID (#17046)

Command:
`cargo xtask goldens bless python_module_string_reader_reexport_shadow --reason "RIPR-SPEC-0311: Python preview findings without a canonical gap name the packet state and Safe next action instead of claiming no gap ID (#17046)"`

Updated:
- `expected/human.txt`

## Pending — python_module_string_reader_reexport_shadow (7)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless python_module_string_reader_reexport_shadow --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_module_string_reader_reexport_shadow (8)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; human text names a static limitation in plain words instead of its wire token

Command:
`cargo xtask goldens bless python_module_string_reader_reexport_shadow --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_module_string_reader_reexport_shadow (9)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #18418 merge 634b9c34baee15240a139d092bfe5d2d0cb2cc12; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/48418678811); note: RIPR-SPEC-0122: print the selected preview verdict on the first State line

Command:
`cargo xtask goldens bless python_module_string_reader_reexport_shadow --reason "..."`

Updated:
- `expected/human.txt`

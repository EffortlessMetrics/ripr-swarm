# Golden Output Changes

## Pending — python_exception_dotted_module_no_credit (1)

Reason:
RIPR-SPEC-0238 / RIPR-SPEC-0108: preserve the #12952 refusal when
`fx.core.py` cannot supply the imported package module `fx.core`.

Operation:
Captured the existing `weakly_exposed` output from the native baseline at
`866c447`, whose Python analysis subtree matches source ancestor `255a20f`.
Used the fixture runner's relative root/diff arguments and inspected Linux
normalization. These are actual baseline captures, not `cargo xtask goldens
bless` or execution of the new import-identity candidate. The unrepaired
`a237b67` native binary reports `exposed` with exception-variant credit on
this exact input. Independent CPython import checks fail to import `fx.core`
on both versions because no package `fx` exists. No pytest run is claimed.

Command shapes (with an absolute scratch cache and `RAYON_NUM_THREADS=1`):

- `<baseline-ripr> check --root fixtures/python_exception_dotted_module_no_credit/input --diff fixtures/python_exception_dotted_module_no_credit/diff.patch --mode fast --json`
- `<baseline-ripr> check --root fixtures/python_exception_dotted_module_no_credit/input --diff fixtures/python_exception_dotted_module_no_credit/diff.patch --mode fast --legend`
- `<baseline-ripr> check --root fixtures/python_exception_dotted_module_no_credit/input --diff fixtures/python_exception_dotted_module_no_credit/diff.patch --mode fast --format human-full`

Required follow-up:
Compare all three surfaces with the rebuilt import-identity candidate and
run the required fixture, golden and evidence-promotion-honesty gates.
The baseline captures do not establish compilation or those gate results.

Updated:

- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_exception_dotted_module_no_credit (2)

Reason:
RIPR-SPEC-0001: Python explain puts Next step before the repair card and drops the duplicated Weakness restatement (#11926)

Command:
`cargo xtask goldens bless python_exception_dotted_module_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_exception_dotted_module_no_credit (3)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless python_exception_dotted_module_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_exception_dotted_module_no_credit (4)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless python_exception_dotted_module_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_exception_dotted_module_no_credit (5)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_exception_dotted_module_no_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_exception_dotted_module_no_credit (6)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_exception_dotted_module_no_credit --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_exception_dotted_module_no_credit (7)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless python_exception_dotted_module_no_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_exception_dotted_module_no_credit (8)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless python_exception_dotted_module_no_credit --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_exception_dotted_module_no_credit (9)

Reason:
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless python_exception_dotted_module_no_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_exception_dotted_module_no_credit (10)

Reason:
RIPR-SPEC-0122: a patch-only (--diff, no --base) check names the missing base as the reason no gap-bound repair start is offered, instead of the Rust-only seam inventory or an incomplete packet (#17363)

Command:
`cargo xtask goldens bless python_exception_dotted_module_no_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_exception_dotted_module_no_credit (11)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_exception_dotted_module_no_credit (12)

Reason:
RIPR-SPEC-0224: a test that asserts only another behavior shows that assertion ungraded, with a matching confidence cap and repair wording (#20254)

Command:
`cargo xtask goldens bless python_exception_dotted_module_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

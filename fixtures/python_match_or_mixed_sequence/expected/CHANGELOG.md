# Golden Output Changes

## Pending — python_match_or_mixed_sequence (1)

Reason:
RIPR-SPEC-0260: a test exercising the retained sequence misses the removed literal (#16300)

Command:
`cargo xtask goldens bless python_match_or_mixed_sequence --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_match_or_mixed_sequence (2)

Reason:
RIPR-SPEC-0260: pin the full human verdict for the mixed sequence case (#16300)

Command:
`cargo xtask goldens bless python_match_or_mixed_sequence --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_match_or_mixed_sequence (3)

Reason:
RIPR-SPEC-0260: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless python_match_or_mixed_sequence --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_match_or_mixed_sequence (4)

Reason:
RIPR-SPEC-0122: a patch-only (--diff, no --base) check names the missing base as the reason no gap-bound repair start is offered, instead of the Rust-only seam inventory or an incomplete packet (#17363)

Command:
`cargo xtask goldens bless python_match_or_mixed_sequence --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_match_or_mixed_sequence (5)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

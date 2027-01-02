# Golden output change: rust_guard_return_changed_guard

Reason:
RIPR-SPEC-0122: #17454, the boundary input t = 200 returns 40 under both > and >= (200 * 2 / 10 and 200 / 5), so the stub command is withheld as same_boundary_output

Command:
`cargo xtask goldens bless rust_guard_return_changed_guard --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

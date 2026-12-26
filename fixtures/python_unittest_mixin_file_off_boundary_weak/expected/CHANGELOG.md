# Golden Output Changes

## Pending — python_unittest_mixin_file_off_boundary_weak (1)

Reason:
RIPR-SPEC-0108: real-repo honesty pair from #17331 (python_unittest_mixin_file_off_boundary_weak), #17412. Re-blessed after main began reading `self.assertTrue(is_small(3))` in the mixin file as a strong oracle: the class stays weakly_exposed because the input misses the `n == 10` boundary, and the repair card moves from `no_strong_oracle` to direct alignment.

Command:
`cargo xtask goldens bless python_unittest_mixin_file_off_boundary_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_unittest_mixin_file_off_boundary_weak (2)

Reason:
RIPR-SPEC-0122: a patch-only (--diff, no --base) check names the missing base as the reason no gap-bound repair start is offered, instead of the Rust-only seam inventory or an incomplete packet (#17363)

Command:
`cargo xtask goldens bless python_unittest_mixin_file_off_boundary_weak --reason "..."`

Updated:
- `expected/human.txt`

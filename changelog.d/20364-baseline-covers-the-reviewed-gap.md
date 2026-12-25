<!-- section: Fixed -->
- `ripr gate check` and `ripr gate evaluate` in `baseline-check` and
  `calibrated-gate` modes no longer let a baseline entry cover a gap nobody
  reviewed. Editing a baselined condition so that a different value is missing
  is reported as new (#20364), and one entry covers one gap when several share
  an identity (#20365). The block reason says why the entry does not apply.
- A baseline from `ripr baseline create --from-check` now joins the gate,
  `ripr baseline diff` and `ripr baseline update` for Rust gaps. Before, the
  whole-repository baseline matched nothing and every existing gap read as new.
  Gate decisions carry the joining id as `check_gap_id` (#20363).

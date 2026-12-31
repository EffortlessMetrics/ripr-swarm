<!-- section: Fixed -->
- `ripr gate` in `calibrated-gate` mode now blocks (exit 3) when the files it
  read were not the head commit's: another commit was checked out, or tracked
  files had uncommitted changes. It only warned before and could exit 0 with a
  gap in the head commit. The other modes still warn (#21184).

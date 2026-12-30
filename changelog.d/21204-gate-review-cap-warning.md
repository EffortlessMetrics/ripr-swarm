<!-- section: Fixed -->
- `ripr gate check` and `ripr gate evaluate --pr-guidance` no longer stay
  silent when the review cap may have left seams on changed lines or in
  changed functions out of the gate input.
  The review lists at most ten seams and the gate judges only those, so a new
  gap ranked below ten advisory ones got no decision and nothing said so. The
  decision now carries a warning with the omitted count, the command prints it
  on stderr, and `calibrated-gate` blocks (exit `3`). The other modes still
  exit `0` with the warning, so the gap itself is not judged yet (#21204).

<!-- section: Added -->
- Review-comments run receipts now carry `phase_timings` with per-phase and
  per-step wall time, including the partial time spent in the phase active
  when a run times out. Each in-progress checkpoint records the open phase
  and the instant it was measured through, so a producer stopped mid-phase
  still leaves that phase in its receipt (#1604).

<!-- section: Added -->
- The `ripr review-comments` run receipt file (`run-receipt.json`) now carries
  `phase_timings` with per-phase and per-step wall time, including the partial
  time spent in the phase active when a run times out. Each in-progress
  checkpoint records the open phase and the instant it was measured through,
  so a producer stopped mid-phase still leaves that phase in its receipt. The
  receipt embedded in the guidance JSON leaves both fields out so that file
  stays reproducible (#1604).

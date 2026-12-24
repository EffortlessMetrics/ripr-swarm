<!-- section: Added -->
- The standalone review-comments `run-receipt.json` now carries
  `phase_timings` with per-phase and per-step wall time, including the partial
  time spent in the phase active when a run times out. Each in-progress
  checkpoint records the open phase and the instant it was measured through,
  so a producer stopped mid-phase still leaves that phase in its receipt. The
  `run_receipt` copy embedded in the review-comments JSON leaves both fields
  out, so that file stays byte-reproducible (#1604).

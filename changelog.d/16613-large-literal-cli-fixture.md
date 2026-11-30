<!-- section: Internal / CI -->
- Reduce the large literal-match CLI regression fixture to 2,000 arms while
  retaining its 25-second check budget, changed-arm finding assertion, and
  separate arm-scaling and lookup-cancellation controls. Add a deterministic
  CLI control for the remaining-budget route wrapper (#16613).

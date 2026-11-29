<!-- section: Internal / CI -->
- The fast-child subprocess poll regression test now proves the exponential
  poll schedule through a scripted running-to-exited child and records the
  requested delays instead of relying on wall-clock timing. Its real-child
  smoke test still keeps the 50 ms bound, but starts the clock only after a
  bounded readiness check reports that the child is running, so process
  creation and initial scheduler delay do not masquerade as poll-loop
  regressions (#16574).

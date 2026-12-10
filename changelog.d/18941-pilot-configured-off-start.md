<!-- section: Fixed -->
- `ripr pilot` no longer prints a `ripr agent repair` start for a gap whose
  class `ripr.toml` turns off for agent results (`[severity.seams]`, or an
  override for the gap's file or crate). The
  start refused that gap; pilot now reads the same setting, ranks a gap that
  can start ahead, reports `configured_off` in the row's `repair_ineligibility`,
  and tells the reader which setting to change (#18941).

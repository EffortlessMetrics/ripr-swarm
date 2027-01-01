<!-- section: Fixed -->
- `ripr baseline create` from a gap-ledger gate decision now writes the open
  gaps instead of an empty baseline, and `ripr baseline diff` counts a reviewed
  gap that such a ledger still lists as open as still present, not as
  suppressed (#21191).

<!-- section: Changed -->
- `ripr_get_repair_card` no longer tells an agent that edits after
  `ripr_refresh` stay invisible: its `currentness.basis` now says each read
  re-checks the card's evidence files and refuses with `stale_snapshot` when
  one changed. The four cross-transport `limitations` sentences repeated on
  every card collapse to one short entry, about 600 bytes off the heaviest
  read in an agent's repair loop (#17485).

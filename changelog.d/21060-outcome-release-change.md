<!-- section: Fixed -->
- `ripr outcome` now says when its two snapshots come from different ripr
  releases, for example a 0.10.0 file compared with a 0.11 one after an
  upgrade. It still compares them, but the receipt and stderr tell you that the
  movement may come from the ripr change and not from a test change (#21060).

<!-- section: Fixed -->
- `ripr pr-ledger record` fills `repair_receipts[].canonical_gap_id` for a
  receipt that names only its seam, using the canonical gap id the supplied
  gap ledger maps that seam to. A seam mapped to several ids, or to none,
  stays null (#19771).

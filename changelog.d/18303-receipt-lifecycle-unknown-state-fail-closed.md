<!-- section: Fixed -->
- A supplied receipt whose `receipt_state` is blank, whitespace or an
  unrecognized token (for example `Verified`) now records `receipt_missing`
  in `ripr pr-ledger record --agent-receipt` and the other receipt-lifecycle
  surfaces instead of echoing the token as if it were a canonical state;
  known spellings stay case-insensitive (#18303).

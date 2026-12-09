<!-- section: Fixed -->
- `ripr_get_repair_card` no longer says "no classified seam owner-discriminated
  binds" an item that `ripr_list_gaps` reports as `seam_gate_refused` or
  `seam_ambiguous`. The refusal now names the refused seam and the repair
  gate's reason, or the candidate seams, as `ripr agent card` and
  `ripr_prepare_repair` do, and routes to `ripr_get_gap` and a test written by
  hand without a retry (#18039).

<!-- section: Fixed -->
- After a failed `ripr_refresh`, `ripr_list_gaps`, `ripr_get_gap`,
  `ripr_get_top_limitation`, `ripr_get_repair_card`, `ripr_prepare_repair` and
  the `ripr://snapshot/{id}` resource now carry the same `stale: true`,
  `freshness_state`, `retained_from` and `failed_request_base` marker as the
  refresh and status documents, so a gap read of the retained snapshot no
  longer looks fresh while status says it is stale (#18296).

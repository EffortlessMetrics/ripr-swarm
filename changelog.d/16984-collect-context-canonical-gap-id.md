<!-- section: Fixed -->
- `ripr.collectContext` accepts the canonical gap id a finding diagnostic
  publishes as `data.diagnostic_id` when passed as `gap_id`, returning that
  finding's context packet; an unresolved `gap_id` error now names
  `finding_id` as the retry route, and `ripr.collectRepairPacket` says that
  `ripr check` writes neither packet source (#16984).

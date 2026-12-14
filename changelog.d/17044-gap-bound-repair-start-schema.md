<!-- section: Docs -->
- The JSON stdout of `ripr agent repair --gap-id <id> --phase before --json`
  is now published as `schemas/ripr/agent-gap-packet.schema.json#/$defs/gap_repair_start`
  (GapRecord packet envelope with `seam_id`, plus `repair_attempt` including the
  `test_runner_cache_guidance`, present only for a TypeScript or JavaScript
  test target) and checked against the real
  command's bytes for a Python and a TypeScript gap. `docs/OUTPUT_SCHEMA.md` now
  says the continuation block's `packet_path` ends in
  `target/ripr/workflow/gap-repair-packet.json` on the gap route and
  `agent-packet.json` on the seam route (#17044).

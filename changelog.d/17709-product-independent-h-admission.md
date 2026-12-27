<!-- section: Internal / CI -->
- H admission checks formatting and workflow and agent-skill source policy
  on a shallow preview without a product cache, fixture fetch or RIPR build.
  G retains full selected policy and product proof (#17709, #11566).
- Queue admission pins its code, release packet and generated-path rules to a
  protected commit. Result checks that the live queue ref still names the
  tested group (#4834).
- `cargo policy qualification-plan` can write and verify a plan for the
  combined candidate. A staged reader checks the planned steps against the
  native job listing for the same attempt. Hosted execution still uses the
  existing gates (#8197, #8195).

<!-- section: Fixed -->
- `ripr pr-evidence --canonical-delta --root <member>` now analyzes the member
  inside a copy of the whole revision, so a committed `ripr.toml` or workspace
  manifest above the member applies to both snapshots as it does in the
  checkout. Before, only the member's subtree was copied and default policy
  applied (#19196).

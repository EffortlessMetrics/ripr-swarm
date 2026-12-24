<!-- section: Fixed -->
- `ripr_prepare_repair` now puts the complete `ripr agent repair --gap-id ... --base ... --root . --phase before` command for a ready item in `next.cli_repair_route`, so an agent following the packet can reach a durable receipt instead of an attempt that reads `superseded`. (#20435)

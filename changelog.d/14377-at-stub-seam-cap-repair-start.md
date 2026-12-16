<!-- section: Fixed -->
- `ripr agent stub --at FILE:LINE` no longer names a repair start for a seam
  past the workspace seam cap, which `ripr agent repair --phase before` would
  refuse. The stub is still printed; only the start line is left out, as
  `--seam-id` already did (#14377).

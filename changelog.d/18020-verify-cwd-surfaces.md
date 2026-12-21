<!-- section: Fixed -->
- Receipt commands for a nested project now embed the rooted
  `(cd -- dir && ...)` verify form instead of a project-relative string that
  fails from the workspace root, and the LSP workspace-status top packet
  carries `verify_cwd` (#18020).

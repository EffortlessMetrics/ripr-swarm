<!-- section: Fixed -->
- `ripr agent brief --json` prints `next.inspect_packet`,
  `next.before_snapshot_command` and `next.after_snapshot_command` as one plain
  command each, without the POSIX-only `mkdir -p ... &&` prefix that cmd.exe
  and Windows PowerShell could not run. A brief that selects a seam now creates
  the empty `target/ripr/workflow` directory under the analyzed root itself, so
  each command still runs when pasted first in a fresh checkout; if the
  directory cannot be created, `warnings` says so (#20656).

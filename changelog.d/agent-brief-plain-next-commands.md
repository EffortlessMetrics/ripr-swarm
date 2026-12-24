<!-- section: Fixed -->
- `ripr agent brief --json` prints `next.inspect_packet`,
  `next.before_snapshot_command` and `next.after_snapshot_command` as one plain
  command each, without the POSIX-only `mkdir -p ... &&` prefix that cmd.exe
  and Windows PowerShell could not run. Create `target/ripr/workflow` under the
  analyzed root before running them; the shell redirect does not create it
  (#20656).

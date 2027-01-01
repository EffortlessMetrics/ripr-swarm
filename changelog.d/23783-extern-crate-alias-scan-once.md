<!-- section: Fixed -->
- `ripr check` on a large Rust workspace no longer parses every file that
  spells `extern` and an audited macro's crate name once per helper chain:
  the workspace-wide check for an `extern crate .. as <name>;` rename is
  read once per name. Results are unchanged (#23783).

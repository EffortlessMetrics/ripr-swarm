<!-- section: Security -->
- The workspace scans behind ripr's cache identity and `ripr rerun`'s
  package graph no longer follow a symlinked `Cargo.toml` or `Cargo.lock`, and
  read each one within a size bound. A member manifest linked to a file
  outside the repository could put a line of that file into `ripr rerun`
  JSON through a TOML parse error, and a link to `/dev/zero` read without
  limit. A manifest that fails to parse is now reported by line and message,
  without quoting its text (#17494).

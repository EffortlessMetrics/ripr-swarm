<!-- section: Internal / CI -->
- Merge groups skip the shard 1 Perl continuation after the required Rust step
  fails. Shard evidence is still uploaded, and PR and manual runs retain Perl
  diagnostics (#17438).

<!-- section: Fixed -->
- Rust workspace discovery no longer walks gitignored directories or nested Git checkouts (for example in-repo agent worktrees), so large ignored trees cannot inflate the diff index and refuse with `diff_scope_oversized`. Files in an ignored directory that a Cargo target is, or loads with `mod`, `#[path]` or `include!`, are still read, tests included (#20757).

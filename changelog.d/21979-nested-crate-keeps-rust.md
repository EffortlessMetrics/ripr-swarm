<!-- section: Fixed -->
- `ripr doctor` keeps Rust in the language list it suggests for a crate deeper than two directories, such as `apps/desktop/src-tauri/Cargo.toml`: the shorter list switched off Rust that `ripr check` analyzes. Doctor no longer calls language detection partial in a repository of about 14,000 entries, where its second walk ran out of the first walk's allowance (#21979).

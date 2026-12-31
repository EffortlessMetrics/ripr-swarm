<!-- section: Fixed -->
- Rust: `ripr status --json` given a `--root` inside a Cargo package, such as `src/`, no longer lists `missing_commands` that run at that directory, where they analyzed no Rust; they name the analysis root, as does the pilot rerun in the routed-to-check warning (#20825).

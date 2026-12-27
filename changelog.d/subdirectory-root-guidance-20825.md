<!-- section: Fixed -->
- Rust: `ripr init`, `ripr doctor` and `ripr check` no longer send you to a `--root` inside a Cargo package, such as `src/`, which analyzed nothing. `check` given such a root now names the package and prints the command to rerun (#20825). Without a `.git` boundary nothing changes.

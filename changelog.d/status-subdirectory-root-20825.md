<!-- section: Fixed -->
- Rust: `ripr status` given a `--root` inside a Cargo package, such as `src/`, no longer recommends a `ripr pilot` at that directory, which ranked nothing. It prints the pilot for the package and the `ripr status --root` to run afterwards (#20825).

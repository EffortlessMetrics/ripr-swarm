<!-- section: Fixed -->
- Rust: `ripr status` given a `--root` inside a Cargo package, such as `src/`, now prints the `ripr pilot` for the package when no repair gap is known, and in its warning after a pilot that found no code there. Both used to print a pilot at that directory, which ranked nothing (#20825).

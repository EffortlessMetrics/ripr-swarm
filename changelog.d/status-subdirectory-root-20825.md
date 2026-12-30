<!-- section: Fixed -->
- Rust: `ripr status` given a `--root` inside a Cargo package, such as `src/`, with no repair gap known or after a pilot that analyzed nothing, no longer prints a `ripr pilot` at that directory, which ranked nothing. It prints the pilot for the package (#20825).

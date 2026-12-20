<!-- section: Fixed -->
- `ripr doctor` at the root of a mixed repository no longer credits a
  cargo-fuzz harness (`fuzz/Cargo.toml`, which `cargo fuzz init` gives its
  own `[workspace]`) as the project's Cargo workspace when the crate it
  fuzzes sits beside it. A nested manifest whose crate roots `ripr check`
  treats only as test-like surface ranks after every other manifest. The
  detected languages line now lists `rust` next to the other languages it
  names when that nested crate is found, matching what `ripr check`
  analyzes (#17341).

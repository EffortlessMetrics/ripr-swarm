<!-- section: Fixed -->
- A Rust workspace holding an in-root directory symlink that reaches no
  manifest or Rust file (ripgrep's `HomebrewFormula -> pkg/brew`) no longer stops ripr from
  confining a fuzz or other binary target's macros to that binary. Before,
  such a link made every `assert_eq!` in the workspace read as "Not credited"
  because `fuzz_target!` mentions it. File links, links that reach a
  Rust file or a manifest, and links outside the root keep the refusal (#17451).

<!-- section: Fixed -->
- Rust: `#[test]` functions in a test file that only a block-level `#[path]
  mod` loads (inside a function body or `const` block) no longer earn test
  credit, because libtest never runs them. A file that libtest also runs
  through a module-level loader keeps its credit (#19920, #19933).

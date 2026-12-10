<!-- section: Changed -->
- Rust: a change ripr cannot classify and that no test calls directly, such
  as a changed `const` read by a branch condition, no longer reads a bare
  unknown that names nothing. When a call chain from a test reaches its
  function, the finding names that test, its entry point and the function, so
  you know which path to inspect. The finding stays unknown and no credit is
  added (#19011).

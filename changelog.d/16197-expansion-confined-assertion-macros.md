<!-- section: Fixed -->

- Rust: an unread `include!`, or a macro whose arguments name a core-prelude
  assertion macro such as `assert_eq`, no longer withholds assertion credit
  from every test in the workspace. rustc will not let a name that a macro
  expansion defines shadow the prelude for a call outside that expansion
  (E0659), so such a site can only rebind the macro for tests compiled inside
  it. A test in a library whose unit tests `cargo test` runs, reached through
  that library's ordinary module path, now keeps its credit. Tests in the
  macro call's own file, and files that only a build-script-generated mount
  compiles, stay withheld (#16197, #17332).
  A test whose inputs give the same result on both versions, or that skips the
  changed line, still earns no credit beside an unread `include!`.

<!-- section: Changed -->
- A TypeScript or JavaScript finding whose static limit comes from the changed
  production code (`dynamic_dispatch`, `metaprogramming`, `missing_import_graph`,
  `decorator_indirection`) no longer tells the reader to add a test, to import
  the owner in the test, or to rerun `ripr check` to clear it. Its `Next:` line
  (human-full and MCP) says a test cannot clear the limit and to check the
  result by hand or confirm it with real mutation testing; Rust, Python and
  Perl wording is unchanged (#17693).

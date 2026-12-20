<!-- section: Changed -->
- A one-line edit of a same-file owner-macro invocation
  (`def_add!(add_five, 5);` to `def_add!(add_five, 2 + 3);`) is now classified
  as an edit of the generated function's return. An exact assertion on that
  function's return reads `exposed` through the owner-return pin; a weak or
  masked assertion, a shadowing function, a second invocation of the name, or
  a macro outside the bounded expansion stays `static_unknown` under
  `rust_indirect_owner_call_unresolved` (#9478).
- Generated-owner credit now follows `super::` and other qualified calls,
  macro templates that spell the function name, and owners inside `r#` modules,
  while rival macros and shadowing definitions still refuse (#19550).

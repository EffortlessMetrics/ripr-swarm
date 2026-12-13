<!-- section: Changed -->
- A Rust owner defined by a same-file, one-arm `macro_rules!` whose transcriber
  is one `fn` (`def_add!(add_five, 2 + 3);`) is now read as the function it
  generates. Its finding stays `static_unknown` under
  `rust_indirect_owner_call_unresolved`, and the advice now says ripr read the
  generated function. Other item macros keep the earlier advice (#9478).

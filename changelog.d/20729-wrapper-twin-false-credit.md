<!-- section: Fixed -->
- A Rust function that no test calls no longer reads `exposed` through a test of
  another function with the same name when a trait method or nested `fn` shares
  that name, or when a library-and-binary package invokes an item macro inside
  an inline module; it reads `static_unknown` again (#20729).

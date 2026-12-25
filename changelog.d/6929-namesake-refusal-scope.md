<!-- section: Fixed -->
- When the only refused `assert_eq!` near a changed free function calls a
  same-named associated or method function (`Other::parse(..)` beside the changed
  `parse`), `ripr check` no longer says the assertion's context is unestablished,
  no longer names that assertion as "Not credited", and gives the ordinary "add
  an assertion" next step. (#6929)

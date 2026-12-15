<!-- section: Fixed -->
- Rust: a returned comparison changed from `>` to `>=` no longer reads
  `exposed` when the only exact whole-return assertion is on a far input
  (`assert_eq!(gate(100), true)`) and the boundary inputs are called without
  an oracle, or asserted only on a same-named sibling owner. The
  `return_value` finding now pairs like its `predicate` twin and reads
  `weakly_exposed`; a test that asserts both sides of the edge stays
  `exposed` (#16114).
- Rust: same-test boundary pairing reads a record literal argument's own
  field (`adult(&P { age: 18, score: 7 })` for `p.age >= 18`) when the owner
  reads that parameter only through named fields, so such a test keeps
  `exposed` on both findings. A field the owner overwrites (`p.age = 30;`)
  or touches through `&mut` or a method call (`p.age.add_assign(12)`) no
  longer counts as an input from the literal (#16114).
- Rust: a returned comparison still reads `exposed` when the test binds its
  only owner call (`let got = score(2);`) and pins that binding through a
  check helper (`check(got, true)?`), and a `write!(..)` tail is no longer
  mistaken for a returned comparison (#16114).

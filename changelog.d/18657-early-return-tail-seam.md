<!-- section: Fixed -->
- Repo seam grip (`ripr pilot`, repair inventories): a seam after an
  `if <condition> { ...; return ...; }` in the same block no longer reads
  `strongly_gripped` when every related test's owner call takes that early
  return. With the same readable guard as the enclosing-`if` reading (one
  comparison between an unchanged owner parameter and a numeric literal or
  integer `const`), a block with no nested block that ends in `return`, and an
  `if` that starts a statement, the seam reads `activation_unknown`. One input
  that falls through, an input ripr cannot resolve, an `else if`, a related
  test that reaches the owner through a helper, or any other caller of the
  owner keeps the previous reading (#18657).

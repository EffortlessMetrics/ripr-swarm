<!-- section: Fixed -->
- Repo seam grip (`ripr pilot`, repair inventories): a seam inside an `if`
  block that every related test's owner call leaves unentered no longer reads
  `strongly_gripped` from the call alone. When the block is the `then` or the
  plain `else` of one comparison between an unchanged owner parameter and a
  numeric literal (an `f32`/`f64` float literal included) or an integer
  `const`, and every related call passes a literal on the other side, the
  seam reads `activation_unknown`, as a seam inside an unselected `match` arm
  already does. An input ripr cannot resolve, one call that enters the block
  in a test ripr reads (an `#[ignore]`d or `#[should_panic]` test carries no
  input), a related test that reaches the owner through a helper, any other
  caller of the owner, or an `else` after an `else if` keeps the previous
  reading (#18636).

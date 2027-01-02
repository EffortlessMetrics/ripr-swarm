<!-- section: Fixed -->
- Two kinds of Rust source no longer make `ripr check` run for a minute or
  more: a long chain of wrappers that each pass one parameter twice
  (`h1(n + n)`), and a long line of text in another script without spaces,
  such as a generated table in a comment. A chain that grows too large to
  evaluate is now reported as unknown (#22021, #22019).

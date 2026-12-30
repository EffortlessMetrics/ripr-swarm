<!-- section: Changed -->
- VS Code: `ripr: Show Status`, `ripr: Show Receipt Status` and
  `ripr: Show Route Quality` say in words what they used to print as state
  tokens. The workspace status line gives one sentence per run state and keeps
  the token after it, for example "The last analysis finished and recorded no
  limit. (state: full)". Where the server has no receipt, repair attempt or
  route quality report to give, the line says ripr has none to show instead of
  `not_available`, and says so when the server did not look because nothing is
  analyzed yet or no single workspace root is selected. A known reason gets a
  sentence with its token after it. Values the server reports are printed
  unchanged, and a state or reason the extension does not know is printed as
  it arrived (#20306).

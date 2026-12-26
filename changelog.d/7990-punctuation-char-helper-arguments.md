<!-- section: Fixed -->
- A check helper called with a punctuation char or byte literal such as
  `','`, `b')'` or `'"'` now lends that value to a changed match arm instead
  of splitting inside the literal. A literal that selects another arm still
  earns nothing. (#7990)

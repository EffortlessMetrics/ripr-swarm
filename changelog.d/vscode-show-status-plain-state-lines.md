<!-- section: Changed -->
- VS Code: `ripr: Show Status`, `ripr: Show Receipt Status` and
  `ripr: Show Route Quality` say in words what they used to print as state
  tokens. The workspace status line gives one sentence per run state and keeps
  the token after it, for example "The last analysis finished and recorded no
  limit. (state: full)". A missing receipt, repair attempt or route quality
  report reads "none recorded yet" or "no usable route quality report found
  yet" instead of `not_available`. Values the server reports are printed
  unchanged, and a run state the extension does not know is printed as it
  arrived (#20306).

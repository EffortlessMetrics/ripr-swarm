<!-- section: Changed -->
- `ripr check` scans a Python function body once per name when it looks for
  rebindings of a compared value, instead of once per changed line, so many
  changed lines inside one large function cost less (#16443).

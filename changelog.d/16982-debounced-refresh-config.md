<!-- section: Fixed -->
- The language server no longer publishes the previous diagnostic profile when
  a pulled `workspace/configuration` answer lands while a `didOpen`, `didSave`
  or `didClose` refresh is waiting out its debounce; the refresh now uses the
  settings current when it is submitted (#16982).

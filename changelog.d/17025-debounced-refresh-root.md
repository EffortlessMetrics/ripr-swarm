<!-- section: Fixed -->
- When the workspace folder is removed and another added while a `didOpen`,
  `didSave` or `didClose` refresh is waiting out its debounce, the language
  server now requests analysis of the new folder instead of submitting a
  request for the removed one that could displace the new folder's refresh
  (#17025).

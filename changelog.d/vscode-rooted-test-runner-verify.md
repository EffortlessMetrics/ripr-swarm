<!-- section: Fixed -->
- VS Code: a gap verify command of the form
  `(cd -P -- <workspace> && <test runner> ...)` can be copied. The extension
  refused every one because it read the wrapper's own `&&` as unsafe. A
  second command, a redirect or another directory is still refused (#4001).

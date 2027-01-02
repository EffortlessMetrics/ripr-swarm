<!-- section: Fixed -->
- A complete TypeScript or JavaScript repair packet no longer follows its
  `ripr agent repair` recommendation with only "`ripr repair` covers Rust
  files only". The note now says that the `ripr agent repair` start
  `ripr check` prints runs it. A change only to test code no longer labels
  its recovery "inspect the failure". The JSON recovery kind is now
  `verify_separately`, because nothing failed (#20835).

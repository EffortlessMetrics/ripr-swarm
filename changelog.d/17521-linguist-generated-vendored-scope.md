<!-- section: Changed -->
- `ripr check` now leaves out changed files your `.gitattributes` marks
  `linguist-generated` or `linguist-vendored`, in every language, and names
  them in a scope note instead of reporting "no test path" findings on
  protobuf, GraphQL, ORM or bundler output. `--committed` reads the
  attributes at `HEAD`, so an uncommitted `.gitattributes` edit cannot hide a
  committed change. Unset the attribute (`path -linguist-generated`) to
  analyze a file again (#17521).

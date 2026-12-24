<!-- section: Internal / CI -->
- The `merge-ready` request now runs `cargo fmt --check` on the admitted preview
  in its policy preflight job, so an unformatted pull request is refused before
  it can enter the merge queue (#17195).

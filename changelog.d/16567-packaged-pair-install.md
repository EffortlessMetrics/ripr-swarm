<!-- section: Internal / CI -->
- The qualified release harness now installs the publish-stage `ripr` archive
  with `ripr-contract` taken from the exact companion archive packaged beside
  it, retaining and rechecking both archive identities instead of resolving the
  contract through the checkout or registry (#16567).

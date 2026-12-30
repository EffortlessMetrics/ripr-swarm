<!-- section: Internal / CI -->
- The release rehearsal builds the packaged `ripr-contract` docs again: a doc
  comment no longer links a private constant, which `-D
  rustdoc::private-intra-doc-links` refused (#22541).

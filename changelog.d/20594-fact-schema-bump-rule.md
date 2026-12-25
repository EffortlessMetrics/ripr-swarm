<!-- section: Internal / CI -->
- The Python and TypeScript per-file fact schema numbers no longer move for a new or changed fact field: an entry is only ever read by the build that wrote it, which two new tests pin. Fifteen such bumps in two weeks each edited the same line and conflicted with one another (#20594).

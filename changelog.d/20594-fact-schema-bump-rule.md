<!-- section: Internal / CI -->
- The Python and TypeScript per-file fact schema numbers no longer move for a new or changed fact field: an entry is keyed by the build identity as well as the schema number, which new tests pin. Fifteen such bumps in two weeks each edited the same line and conflicted with one another (#20594).

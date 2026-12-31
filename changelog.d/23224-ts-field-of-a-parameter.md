<!-- section: Fixed -->
- TypeScript: after an edit of `o.limit = 3` in a function that returns `o`, a
  test that checks only another field (`expect(f(x).name)`) no longer reads
  `exposed`, and one that checks the edited field through a local
  (`const r = f(x)`, `expect(r.limit)`) now does (#23224).

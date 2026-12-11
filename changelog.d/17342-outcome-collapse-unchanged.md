<!-- section: Changed -->
- `ripr outcome` Markdown output no longer prints one bullet per unchanged
  spot when more than 10 spots kept the same grip class and evidence. It
  prints one count line per no-movement reason and points to
  `--format json`, which still lists every spot. A spot whose grip class
  stayed the same but whose evidence changed is still listed. On a
  repo-wide no-op comparison this cut the report from 535 bullets (91 KB)
  to one line (#17342).

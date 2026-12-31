<!-- section: Changed -->
- `ripr check` on Python no longer lexes a whole file again for every
  changed line when it asks whether the line sits inside a multi-line
  string. The file is lexed once for all its changed lines. A repeat check
  of ten commits of pytest went from 6.4 s to 4.9 s, pandas from 23.6 s to
  22.3 s and sqlalchemy from 20.8 s to 19.2 s. No finding changes (#20592).

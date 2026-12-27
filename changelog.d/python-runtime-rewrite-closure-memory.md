<!-- section: Fixed -->
- `ripr check` on a large Python project no longer runs out of memory when the
  diff touches a Python file. The check for methods replaced at run time from
  another module read up to 256 imported files again for every class in the
  project and kept a parsed copy of each; a 24-line diff in `django/django`
  ran past 13.6 GB and was stopped by the system after more than two
  minutes. Each imported file is now read once per run: the same diff takes
  about 9 s cold and 4.5 s warm at under 700 MB. No finding changes (#20335).

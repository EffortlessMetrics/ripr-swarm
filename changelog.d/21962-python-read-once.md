<!-- section: Fixed -->
- `ripr check` on a Python file with many changed functions no longer reads
  the whole workspace again for each function: the search for other uses reads
  each file once for all of them (#21962).

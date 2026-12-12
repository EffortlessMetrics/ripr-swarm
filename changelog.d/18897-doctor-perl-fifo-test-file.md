<!-- section: Fixed -->
- `ripr doctor` no longer hangs when the checkout has a FIFO at a `t/*.t`
  path. The Perl test files it reads for framework detection are read only
  from a regular file, so a FIFO is refused and no framework is named from a
  file the doctor could not read (#18897).

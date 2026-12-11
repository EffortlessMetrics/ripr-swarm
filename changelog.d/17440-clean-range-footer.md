<!-- section: Fixed -->
- `ripr check` omits the skipped-file warning when the committed Git range
  is provably empty. Ranges with only deletions or submodule changes still
  explain why the analyzer found no files (#17440).

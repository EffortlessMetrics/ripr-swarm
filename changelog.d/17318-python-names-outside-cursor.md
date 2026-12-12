<!-- section: Fixed -->
- The Python constant-arithmetic rule no longer rescans every skipped test
  body for every token of a file. The names a file spells outside its
  selected test bodies are now read with one forward cursor over the
  skipped and the definition ranges, so a file with many tests no longer
  costs time quadratic in their number. The names read are unchanged
  (#17318).

# RIPR-SPEC-0243 addendum: a blank outside ASCII between tokens is a space

**Behavior, before the verdict ladder (#22792).** JavaScript takes a no-break
space (U+00A0), U+1680, U+2000 to U+200A, U+202F, U+205F and U+3000
wherever it takes a space. Between tokens each of them reads as one space, in
every file and in the lines of the diff, so how the code is spaced does not
change a finding. In a string, a template, a regular expression, a comment or
JSX text it stays the character it is. The line ends U+2028 and U+2029 are not
blanks here, and neither is U+FEFF.

A removed line keeps its blanks where the new file still holds some outside its
code: the old file is not read for it, and the line alone does not tell JSX text
from code.

A finding quotes its line with the spaces it was read with, so a quoted line can
differ from the file in such a blank, and in nothing else.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/plain_blanks.rs` spells the text;
  `bounded_read.rs` calls it for every source it reads, and `mod.rs` for the
  changed lines.

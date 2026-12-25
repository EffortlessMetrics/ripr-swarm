<!-- section: Fixed -->
- TypeScript: a literal table held in a constant (`const rows = [[0, 0]]; it.each(rows)(..)`) and a `for (.. of ..)` loop over literal rows or values are read row by row, like a table written in the `it.each` call. Rows that give the same result before and after the change no longer earn `exposed` (#21502).

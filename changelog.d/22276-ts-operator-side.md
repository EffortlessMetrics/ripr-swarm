<!-- section: Fixed -->
- TypeScript preview: when only a comparison's operator changed and both versions
  agree at the compared value (`x === 10` to `x >= 10`), ripr asked for a test at
  `10`, which shows nothing, and never credited a test that tells them apart. It
  now asks for `11` and credits an exact test at an input where the two versions
  are seen to return different values (#22276).

<!-- section: Fixed -->
- TypeScript edits that only respell a literal (quote style, an
  interpolation-free template, or the same numeric value in another base or
  notation) now read `infection_unknown` under the `literal_respell` shape
  instead of `exposed`, since no input can tell the spellings apart (#19469).

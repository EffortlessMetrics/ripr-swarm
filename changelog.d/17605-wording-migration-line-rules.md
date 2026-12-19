<!-- section: Internal / CI -->
- The golden wording migration table now also takes line rules, for old lines
  that hold a per-fixture path or that become one of several new lines. A rule
  matches one old span (prefix, a single path token, suffix) and accepts only
  the listed replacements on that line; every other line must still match
  (#17605).

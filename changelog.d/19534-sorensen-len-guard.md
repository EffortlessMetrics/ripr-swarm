<!-- section: Fixed -->
- `ripr check` now credits an exact or tolerance-macro pin of a changed early
  return behind a rebuilt-parameter length guard (`if a.len() < 2 || b.len() < 2`
  after the whitespace-strip rebuild `let`s of strsim's `sorensen_dice`), when
  the pinned literals' rebuilt byte-lengths provably take the guard in both
  versions and the pin tells the two returned literals apart (#19534).

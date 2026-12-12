<!-- section: Changed -->
- The `ripr init --agents` instruction block now treats rows counted in
  `unconfirmed_gaps=` as gaps to test instead of a `gaps=0` STOP, has VERIFY
  run the full test suite once (an existing test that now fails means STOP,
  not pinning the new behavior), and says to `git add -N` an `unanalyzed=`
  file only when the change needs it. (#17745)

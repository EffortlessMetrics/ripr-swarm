<!-- section: Fixed -->
- A changed Python raise whose message is on the next line or in a local now
  gets the message in its missing check, `raises E matching "..."`. It named
  only the type, so a test that already checked the type was asked for the
  same thing again (#20586).
- `ripr explain --format agent` now says what to write for a Rust gap that
  names no value (`advice=`) and which assertion ripr read but did not credit,
  with the reason (`not_credited=`). An open TypeScript or JavaScript gap
  carries its missing-check text too (#21807).

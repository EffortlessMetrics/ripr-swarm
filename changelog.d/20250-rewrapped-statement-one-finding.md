<!-- section: Fixed -->
- `ripr check` no longer reports every line of a Rust statement that an edit
  also re-wrapped. Adding one call to a one-line method chain that rustfmt then
  splits over five lines gives one finding, on the added call, instead of five;
  lines that hold no changed code are left out. A statement that only lost a call
  is still reported in full (#20250).

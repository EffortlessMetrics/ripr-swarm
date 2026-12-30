<!-- section: Fixed -->
- Python `later_raise` scanning no longer re-counts newlines from the start of
  the file on every statement lookup, which made wide changes in very large
  modules slow (#20758).
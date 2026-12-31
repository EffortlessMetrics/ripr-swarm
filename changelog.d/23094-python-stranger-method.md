<!-- section: Fixed -->
- Python: a test that only checks a method of another class no longer counts as
  proof for a changed method of the same name because it spells a word of the
  changed line, such as a local named `message`. This also
  holds when a parametrize table builds the object of the other class (#23094).

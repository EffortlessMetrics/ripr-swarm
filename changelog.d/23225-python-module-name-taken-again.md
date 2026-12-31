<!-- section: Fixed -->
- A Python test no longer counts as proof for a changed function when its file,
  or the package it imports from, has put another object under the imported
  module's name (`from pkg import core`, then `core = Fake`). (#23225)

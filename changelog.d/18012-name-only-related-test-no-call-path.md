<!-- section: Fixed -->
- An assertion-free test linked to the changed code only by a name token or
  owner-named test no longer reads `has no assertion` beside reach text saying
  no test is seen calling the owner. It now reads `no established call path to
  the changed code; linked by name only`, matching file and module links, and
  JSON `miss` is `no_call_path` (#18012).

<!-- section: Fixed -->
- A Python test that patches a name the changed owner cannot reach, such
  as `patch("os.getcwd")` in a test of an owner that never mentions `os`
  or `getcwd`, no longer reads `static_unknown` under the `mocked_module`
  limit when every mock site is a single-line literal dotted target
  sharing no name with the owner's file. The owner must run only code of
  its own file; an owner that calls into another file and ambiguous mock
  shapes keep the limit (#9098).

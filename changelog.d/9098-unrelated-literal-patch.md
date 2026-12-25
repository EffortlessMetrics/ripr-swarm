<!-- section: Fixed -->
- A Python test that patches a name the changed owner cannot reach, such
  as `patch("os.getcwd")` in a test of an owner that never mentions `os`
  or `getcwd`, no longer reads `static_unknown` under the `mocked_module`
  limit when every mock site is a single-line literal dotted target
  sharing no name with the owner's file. The owner must run only code of
  its own file, on literal arguments, defaults and module variables; an
  owner that can run another file's code and ambiguous mock
  shapes keep the limit (#9098).

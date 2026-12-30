<!-- section: Fixed -->
- Python: a changed module-level constant is no longer reported as having no
  test when a test uses a name from that module, directly or through a package
  that re-exports it. It reads `static_unknown`, and the limit names the test
  (#20580).

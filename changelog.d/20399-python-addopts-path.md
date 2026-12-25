<!-- section: Fixed -->
- Python: a pytest `addopts` that names a test folder, such as
  `addopts = "--strict-markers --maxfail 1 tests/"`, no longer turns every
  finding into `static_unknown`. A test outside the named folders gets no
  credit (#20399).

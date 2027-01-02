<!-- section: Changed -->
- Python: a project whose tests hold thousands of methods in one class, such as
  `idna`, is checked faster: the class and its file are read once, not once per
  test. (#23539)

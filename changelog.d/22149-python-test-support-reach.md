<!-- section: Bug Fixes -->

When a package `__init__.py` lists a submodule in `__all__`, an unread test that does `from pkg import *` and calls `m.check(...)` can now count toward exposing an edit in `pkg/m.py` (#22149).
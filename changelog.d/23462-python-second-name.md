<!-- section: Fixed -->
- Python: ripr no longer says that no test reaches a method when a test of its class uses the method under a second name, such as `bag &= other` with `__iand__ = keep`. It now says that it cannot tell (#23462)

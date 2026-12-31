<!-- section: Fixed -->
- Python: a same-class `getattr` name dispatch is no longer dropped for the whole file because a method writes on its own object (`setattr(self, key, value)`, `delattr(self, name)`, `self.__dict__`, `vars(self)`, `locals()`). Any other dynamic write in the file still leaves the dispatch unread (#21643).

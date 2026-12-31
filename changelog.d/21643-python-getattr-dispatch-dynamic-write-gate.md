<!-- section: Fixed -->
- Python: a same-class `getattr` name dispatch is no longer dropped for the whole file because the file calls `setattr`, `delattr`, `vars`, `locals` or `globals`, or touches `__dict__` or `sys.modules` somewhere. The dispatch is still unread when the file could replace `getattr` itself: it binds or assigns the name, star-imports, or spells `getattr` as data (#21643).

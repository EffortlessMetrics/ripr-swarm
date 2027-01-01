<!-- section: Fixed -->
- Python: a changed key in `kwargs.get('key')`, `kwargs.pop('key', default)`
  or the same lookup on a dict parameter no longer reads `exposed` when no
  related test supplies the old or the new key; it is `weakly_exposed` and
  asks for a call that passes one of them (#20684).

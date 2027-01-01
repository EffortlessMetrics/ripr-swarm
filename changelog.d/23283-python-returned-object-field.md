<!-- section: Fixed -->
- Python: a changed field of a returned object no longer reads as noticed when
  the tests check only another field, also when the value is computed
  (`Total(net=n + 1, lines=1)`) or the object is a `NamedTuple`, a `namedtuple`
  or a `SimpleNamespace` (#23283).

<!-- section: Fixed -->
- Python preview: an assertion that reads a same-named attribute of an
  unrelated object (`Label.render == "string"`) no longer reads as a check of
  the changed method just because the test also calls that method elsewhere.
  Such changes now read `weakly_exposed`; assertions that call the method on
  an instance of its class keep their credit (#19180).

<!-- section: Fixed -->
- Python: a module-bound `patch` (a parameter, property, attribute or dict key
  such as `version.patch`) is no longer treated as a `unittest.mock.patch`
  namespace writer, so such a library module is no longer opaque and a
  raise-message edit pinned by a different raise stays `weakly_exposed`.
  `patch` still counts when imported, star-imported, or when the module names
  `mock`, `mocker` or a dynamic importer (#18112), including an import after
  a suite colon such as `if True: from helpers import patch`, and when it is
  read off an imported name, such as `helpers.patch(...)` or
  `getattr(helpers, "patch")(...)` after `import helpers`, or called on a
  dotted target such as `m.patch("demo.LIMIT", 5)` (#18337).

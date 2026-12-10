<!-- section: Fixed -->
- Python: a changed module function that tests reach only through a long
  chain of callers (a parser's leaf under `loads`) is no longer reported as
  having no test. `ripr check` follows up to twelve calls and 64 callers from
  the changed function, reads the reaching tests as reach-only
  (`weakly_exposed`, never `exposed`), and names the
  `python_transitive_reach_unresolved` limitation when the callers go further
  than that. (#18927)
